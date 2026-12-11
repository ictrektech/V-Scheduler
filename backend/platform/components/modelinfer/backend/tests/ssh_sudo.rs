//! Uses a local Docker fixture bound to a random loopback port.
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};

use modelinfer::{
    error::codes,
    ssh::{RealSshExec, SshExec, SshTarget},
};

fn docker(args: &[&str]) -> String {
    let command = Command::new("docker")
        .args(args)
        .output()
        .expect("run Docker fixture");
    assert!(
        command.status.success(),
        "Docker {} failed: {}",
        args[0],
        String::from_utf8_lossy(&command.stderr)
    );
    String::from_utf8(command.stdout).unwrap().trim().to_owned()
}

struct SshFixture {
    container: String,
    work: tempfile::TempDir,
    port: u16,
    key: String,
}

impl SshFixture {
    async fn start() -> Self {
        let root = std::env::var_os("MODELINFER_TEST_BUILD_ROOT")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(std::env::var_os("HOME").expect("HOME or MODELINFER_TEST_BUILD_ROOT"))
                    .join("dev/build/V-Scheduler/modelinfer-ssh")
            });
        fs::create_dir_all(&root).unwrap();
        let work = tempfile::Builder::new()
            .prefix("ssh-sudo.")
            .tempdir_in(root)
            .unwrap();
        let key = work.path().join("id_ed25519");
        let status = Command::new("ssh-keygen")
            .args(["-q", "-t", "ed25519", "-N", "", "-f"])
            .arg(&key)
            .status()
            .unwrap();
        assert!(status.success(), "could not generate ephemeral SSH key");
        let image = match std::env::var("MODELINFER_TEST_SSH_IMAGE") {
            Ok(image) => image,
            Err(_) => {
                let context = work.path().join("context");
                fs::create_dir(&context).unwrap();
                fs::write(
                    context.join("Dockerfile"),
                    include_str!("fixtures/ssh-sudo/Dockerfile"),
                )
                .unwrap();
                let image = "modelinfer-ssh-sudo-test".to_owned();
                let status = Command::new("docker")
                    .args(["build", "--progress", "plain", "-t", &image])
                    .arg(context)
                    .status()
                    .expect("build isolated SSH test image");
                assert!(status.success(), "SSH fixture image build failed");
                image
            }
        };
        let private_key = fs::read_to_string(&key).unwrap();
        let mount = format!(
            "{}:/fixture-key.pub:ro",
            key.with_extension("pub").display()
        );
        let container = docker(&[
            "run",
            "-d",
            "--pull",
            "never",
            "-p",
            "127.0.0.1::22",
            "-v",
            &mount,
            &image,
        ]);
        let mut fixture = Self {
            container,
            work,
            port: 0,
            key: private_key,
        };
        for user in ["root", "admin", "nopass", "denied", "ttyuser"] {
            let passwd = docker(&["exec", &fixture.container, "getent", "passwd", user]);
            let home = passwd.split(':').nth(5).expect("fixture user home");
            let directory = format!("{home}/.ssh");
            docker(&[
                "exec",
                &fixture.container,
                "install",
                "-d",
                "-m",
                "700",
                "-o",
                user,
                "-g",
                user,
                &directory,
            ]);
            docker(&[
                "exec",
                &fixture.container,
                "install",
                "-m",
                "600",
                "-o",
                user,
                "-g",
                user,
                "/fixture-key.pub",
                &format!("{directory}/authorized_keys"),
            ]);
        }
        let address = docker(&["port", &fixture.container, "22/tcp"]);
        fixture.port = address
            .strip_prefix("127.0.0.1:")
            .expect("SSH fixture on loopback")
            .parse()
            .unwrap();
        tokio::time::timeout(Duration::from_secs(10), async {
            while tokio::net::TcpStream::connect(("127.0.0.1", fixture.port))
                .await
                .is_err()
            {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .expect("isolated SSH server did not start");
        fixture
    }
}

impl Drop for SshFixture {
    fn drop(&mut self) {
        let _ = Command::new("docker")
            .args(["rm", "-f", &self.container])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

#[tokio::test]
#[ignore = "requires a local Docker daemon and ssh-keygen"]
async fn root_and_sudo_ssh_matrix() {
    let fixture = SshFixture::start().await;
    let port = fixture.port;
    let key = &fixture.key;
    let ssh = RealSshExec::new();
    let root = SshTarget::new("127.0.0.1", port, "root", "root-test-password");
    let targets = [
        root.clone(),
        SshTarget::private_key("127.0.0.1", port, "root", key),
        SshTarget::new("127.0.0.1", port, "admin", "sudo-test-password"),
        SshTarget::private_key("127.0.0.1", port, "admin", key)
            .with_sudo_password("sudo-test-password"),
        SshTarget::new("127.0.0.1", port, "nopass", "nopass-test-password"),
        SshTarget::private_key("127.0.0.1", port, "nopass", key),
        SshTarget::private_key("127.0.0.1", port, "nopass", key)
            .with_sudo_password("ignored-'$()-secret"),
    ];
    let data = tempfile::NamedTempFile::new_in(fixture.work.path()).unwrap();
    std::fs::write(data.path(), b"uploaded\0bytes\n").unwrap();
    for (i, target) in targets.iter().enumerate() {
        ssh.test(target).await.unwrap();
        let out = ssh
            .run(
                target,
                "id -u; printf '%s' \"quoted ' text\" | cat; printf '\\n%s\\n' \"$HOME\"",
            )
            .await
            .unwrap();
        assert!(out.success(), "{out:?}");
        assert_eq!(out.stdout, "0\nquoted ' text\n/root\n");
        if target.user != "root" {
            let out = ssh
                .run(target, "if read -r secret; then exit 99; fi; printf clean")
                .await
                .unwrap();
            assert_eq!(out.stdout, "clean");
            assert_eq!(out.exit_code, 0);
        }
        let path = format!("/root/upload-{i}");
        ssh.upload(target, data.path(), &path).await.unwrap();
        let out = ssh
            .run(target, &format!("stat -c '%U:%a' {path}; cat {path}"))
            .await
            .unwrap();
        assert_eq!(out.stdout.as_bytes(), b"root:644\nuploaded\0bytes\n");
        assert_eq!(
            ssh.run_with_timeout(target, "exit 17", Duration::from_secs(5))
                .await
                .unwrap()
                .exit_code,
            17
        );
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        ssh.stream(target, "id -u; printf streamed", tx, Duration::from_secs(5))
            .await
            .unwrap();
        let mut stream = Vec::new();
        while let Some(chunk) = rx.recv().await {
            stream.extend(chunk);
        }
        assert_eq!(stream, b"0\nstreamed");
        println!(
            "PASS {} / {} / sudo={} (run, upload, timeout, stream)",
            target.user,
            target.auth.kind(),
            !target.sudo_password.is_empty()
        );
    }
    let admin = &targets[2];
    // 取消日志订阅后立即释放通道，不等待远端持续命令自行结束。
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let stream_target = admin.clone();
    let following = tokio::spawn(async move {
        RealSshExec::new()
            .stream(
                &stream_target,
                "printf ready; while :; do sleep 1; done",
                tx,
                Duration::from_secs(5),
            )
            .await
    });
    assert_eq!(rx.recv().await.unwrap(), b"ready");
    drop(rx);
    tokio::time::timeout(Duration::from_secs(3), following)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    // shell 路径引用及大 stderr 输出不会破坏命令或造成窗口死锁。
    ssh.upload(admin, data.path(), "/root/with ' quotes and spaces")
        .await
        .unwrap();
    let out = ssh
        .run(admin, "head -c 262144 /dev/zero >&2; printf done")
        .await
        .unwrap();
    assert_eq!(out.stdout, "done");
    assert_eq!(out.stderr.len(), 262144);
    assert!(
        ssh.upload(admin, data.path(), "/missing-directory/file")
            .await
            .is_err()
    );
    assert_eq!(
        ssh.run(&root, "find /tmp -maxdepth 1 -name 'modelinfer-upload.*'")
            .await
            .unwrap()
            .stdout,
        ""
    );

    for target in [
        SshTarget::private_key("127.0.0.1", port, "admin", key),
        SshTarget::new("127.0.0.1", port, "admin", "sudo-test-password")
            .with_sudo_password("wrong"),
        SshTarget::new("127.0.0.1", port, "denied", "denied-test-password"),
        SshTarget::private_key("127.0.0.1", port, "denied", key),
        SshTarget::new("127.0.0.1", port, "ttyuser", "tty-test-password"),
    ] {
        assert_eq!(
            ssh.test(&target).await.unwrap_err().code,
            codes::NODE_SUDO_FAILED
        );
        assert_eq!(
            ssh.upload(&target, data.path(), "/root/rejected")
                .await
                .unwrap_err()
                .code,
            codes::NODE_SUDO_FAILED
        );
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        assert_eq!(
            ssh.stream(&target, "id -u", tx, Duration::from_secs(5))
                .await
                .unwrap_err()
                .code,
            codes::NODE_SUDO_FAILED
        );
        println!("PASS denied {} / {}", target.user, target.auth.kind());
    }
    // 添加后权限撤销、sudo 缺失均即时失败。
    assert!(
        ssh.run(&root, "rm /etc/sudoers.d/modelinfer-test")
            .await
            .unwrap()
            .success()
    );
    assert_eq!(
        ssh.test(&targets[5]).await.unwrap_err().code,
        codes::NODE_SUDO_FAILED
    );
    assert!(
        ssh.run(&root, "mv /usr/bin/sudo /usr/bin/sudo.disabled")
            .await
            .unwrap()
            .success()
    );
    assert_eq!(
        ssh.test(admin).await.unwrap_err().code,
        codes::NODE_SUDO_FAILED
    );
    assert_eq!(
        ssh.upload(&root, Path::new("/nonexistent-local-file"), "/root/no-file")
            .await
            .unwrap_err()
            .code,
        codes::IO_FAILED
    );
}
