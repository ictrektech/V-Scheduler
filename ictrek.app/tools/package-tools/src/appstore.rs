use crate::is_version;
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::Duration,
};

const PORT: &str = "32222";
const FORWARD: &str = "127.0.0.1:18899:127.0.0.1:18090";
const URL: &str = "http://127.0.0.1:18899";
const ASKPASS: &str = "VOS_PACKAGE_ASKPASS";

pub(super) fn askpass_requested() -> bool {
    env::var(ASKPASS).as_deref() == Ok("1")
}

pub(super) fn askpass() -> Result<()> {
    println!(
        "{}",
        env::var("APPSTORE_TOKEN").context("APPSTORE_TOKEN is not configured")?
    );
    Ok(())
}

struct Tunnel {
    _directory: tempfile::TempDir,
    socket: PathBuf,
    target: String,
}

impl Tunnel {
    fn open() -> Result<Self> {
        let host = env::var("APPSTORE_IP")
            .ok()
            .filter(|host| !host.is_empty())
            .context("APPSTORE_IP is not configured")?;
        ensure!(
            host.bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"-.:".contains(&byte))
                && !host.starts_with('-'),
            "invalid APPSTORE_IP"
        );
        ensure!(
            env::var("APPSTORE_TOKEN").is_ok_and(|token| !token.is_empty()),
            "APPSTORE_TOKEN is not configured"
        );
        let runner_temp = env::var_os("RUNNER_TEMP")
            .map(PathBuf::from)
            .unwrap_or_else(env::temp_dir);
        let directory = tempfile::Builder::new()
            .prefix("v-scheduler-appstore-")
            .tempdir_in(runner_temp)?;
        let known_hosts = directory.path().join("known_hosts");
        let keys = Command::new("ssh-keyscan")
            .args(["-H", "-p", PORT, &host])
            .output()
            .context("read VOS App Store SSH host keys")?;
        ensure!(
            keys.status.success() && !keys.stdout.is_empty(),
            "VOS App Store SSH host key lookup failed"
        );
        fs::write(&known_hosts, keys.stdout)?;
        let tunnel = Self {
            socket: directory.path().join("ssh"),
            _directory: directory,
            target: format!("tunneluser@{host}"),
        };
        let mut hosts_option = std::ffi::OsString::from("UserKnownHostsFile=");
        hosts_option.push(&known_hosts);
        let status = Command::new("ssh")
            .env(ASKPASS, "1")
            .env("SSH_ASKPASS", env::current_exe()?)
            .env("SSH_ASKPASS_REQUIRE", "force")
            .env("DISPLAY", ":0")
            .args(["-M", "-S"])
            .arg(&tunnel.socket)
            .args([
                "-f",
                "-N",
                "-L",
                FORWARD,
                "-p",
                PORT,
                "-o",
                "BatchMode=no",
                "-o",
                "ExitOnForwardFailure=yes",
                "-o",
                "PreferredAuthentications=password",
                "-o",
                "PubkeyAuthentication=no",
                "-o",
                "ServerAliveInterval=30",
                "-o",
                "ServerAliveCountMax=3",
                "-o",
                "ConnectTimeout=15",
                "-o",
                "StrictHostKeyChecking=yes",
                "-o",
            ])
            .arg(hosts_option)
            .arg(&tunnel.target)
            .stdin(Stdio::null())
            .status()
            .context("open VOS App Store SSH tunnel")?;
        ensure!(status.success(), "VOS App Store SSH tunnel failed");
        for _ in 0..30 {
            let ready = Command::new("curl")
                .args(["-fsS", "--max-time", "2", &format!("{URL}/api/health")])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .context("check VOS App Store health")?;
            if ready.success() {
                return Ok(tunnel);
            }
            ensure!(
                tunnel.control("check"),
                "VOS App Store SSH tunnel exited before becoming ready"
            );
            thread::sleep(Duration::from_secs(1));
        }
        bail!("VOS App Store SSH tunnel did not become ready")
    }

    fn control(&self, operation: &str) -> bool {
        Command::new("ssh")
            .args(["-S"])
            .arg(&self.socket)
            .args(["-O", operation, "-p", PORT, &self.target])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    }
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        self.control("exit");
    }
}

fn package_path(app: &Path, version: &str) -> Result<PathBuf> {
    ensure!(
        is_version(version)
            && version
                .split('.')
                .all(|part| part.len() == 1 || !part.starts_with('0')),
        "invalid release version"
    );
    Ok(app
        .join("dist")
        .join(format!("v_scheduler_{version}_pull.tar")))
}

pub(super) fn build_package(app: &Path, version: &str) -> Result<()> {
    let package = package_path(app, version)?;
    ensure!(
        fs::read_to_string(app.join("VERSION"))?.trim() == version,
        "release tag does not match ictrek.app/VERSION"
    );
    let _tunnel = Tunnel::open()?;
    let status = Command::new(env::current_exe()?)
        .arg("package")
        .arg(app)
        .env("VOS_DEPENDENCY_CATALOG_URL", URL)
        .env("PACKAGE_VERSION", version)
        .env_remove("APPSTORE_TOKEN")
        .status()
        .context("build the VOS pull package")?;
    ensure!(
        status.success() && package.is_file(),
        "VOS pull package build failed"
    );
    Ok(())
}

#[derive(Deserialize)]
struct PublishReply {
    code: i64,
    data: Option<Published>,
}

#[derive(Deserialize)]
struct Published {
    app_id: String,
    version: String,
}

fn confirm_publish(response: &[u8], version: &str) -> Result<Published> {
    let reply: PublishReply =
        serde_json::from_slice(response).context("invalid VOS App Store publish response")?;
    ensure!(
        reply.code == 0,
        "VOS App Store rejected package (code {})",
        reply.code
    );
    let published = reply
        .data
        .context("VOS App Store did not return the published package identity")?;
    ensure!(
        published.app_id == "com.ictrek.v-scheduler" && published.version == version,
        "VOS App Store returned a different app or version"
    );
    Ok(published)
}

fn upload(store: &str, package: &Path) -> Result<Vec<u8>> {
    let mut part = std::ffi::OsString::from("package=@");
    part.push(package);
    for stable in [true, false] {
        let mut command = Command::new("curl");
        command
            .args(["-fsS", "--max-time", "120", "-F"])
            .arg(&part)
            .args(["-F", "force=true"]);
        if stable {
            command.args(["-F", "channel=stable"]);
        }
        let result = command
            .arg(format!("{store}/api/appstore/apps"))
            .output()
            .context("upload package to the VOS App Store")?;
        if result.status.success() {
            return Ok(result.stdout);
        }
    }
    bail!("VOS App Store package upload failed");
}

pub(super) fn publish(app: &Path, version: &str) -> Result<()> {
    let package = package_path(app, version)?;
    ensure!(package.is_file(), "published pull package is missing");
    let _tunnel = Tunnel::open()?;
    let result = confirm_publish(&upload(URL, &package)?, version)?;
    println!(
        "Published {}@{} to VOS App Store",
        result.app_id, result.version
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::TcpListener,
    };

    #[test]
    fn validates_package_name_and_accepts_only_the_requested_release() {
        assert_eq!(
            package_path(Path::new("ictrek.app"), "1.0.20").unwrap(),
            Path::new("ictrek.app/dist/v_scheduler_1.0.20_pull.tar")
        );
        for rejected in ["01.0.20", "../1.0.20", "1.0.20-rc1", "1.0.٢٠"] {
            assert!(package_path(Path::new("ictrek.app"), rejected).is_err());
        }
        let ready = br#"{"code":0,"data":{"app_id":"com.ictrek.v-scheduler","version":"1.0.20"}}"#;
        assert!(confirm_publish(ready, "1.0.20").is_ok());
        assert!(confirm_publish(ready, "1.0.21").is_err());
        assert!(confirm_publish(br#"{"code":1}"#, "1.0.20").is_err());
        assert!(confirm_publish(br#"{"code":0}"#, "1.0.20").is_err());
    }

    #[test]
    fn uploads_the_same_package_when_the_store_requires_the_legacy_form() {
        let root = tempfile::tempdir_in(env::temp_dir()).unwrap();
        let package = root.path().join("fixture.tar");
        fs::write(&package, "fixture-package").unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = thread::spawn(move || {
            for stable in [true, false] {
                let (mut connection, _) = listener.accept().unwrap();
                connection
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut stream = BufReader::new(&mut connection);
                let mut line = String::new();
                stream.read_line(&mut line).unwrap();
                assert!(line.starts_with("POST /api/appstore/apps "));
                let mut length = 0;
                loop {
                    line.clear();
                    stream.read_line(&mut line).unwrap();
                    if line == "\r\n" || line.is_empty() {
                        break;
                    }
                    if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0; length];
                stream.read_exact(&mut body).unwrap();
                let body = String::from_utf8(body).unwrap();
                assert!(body.contains("name=\"package\"; filename=\"fixture.tar\""));
                assert!(body.contains("fixture-package"));
                assert!(body.contains("name=\"force\"\r\n\r\ntrue"));
                assert_eq!(body.contains("name=\"channel\"\r\n\r\nstable"), stable);
                let (status, reply) = if stable {
                    ("400 Bad Request", "{}")
                } else {
                    (
                        "200 OK",
                        r#"{"code":0,"data":{"app_id":"com.ictrek.v-scheduler","version":"1.0.20"}}"#,
                    )
                };
                write!(
                    connection,
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                    reply.len()
                )
                .unwrap();
            }
        });
        let published = confirm_publish(&upload(&base, &package).unwrap(), "1.0.20").unwrap();
        assert_eq!(published.version, "1.0.20");
        server.join().unwrap();
    }
}
