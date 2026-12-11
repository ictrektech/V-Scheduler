use reqwest::Client;
use std::{
    env,
    fs::{self, File, Permissions},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};

pub fn docker(args: &[&str]) -> String {
    let command = Command::new("docker")
        .args(args)
        .output()
        .expect("run Docker");
    assert!(
        command.status.success(),
        "Docker {} failed: {}",
        args[0],
        String::from_utf8_lossy(&command.stderr)
    );
    String::from_utf8(command.stdout).unwrap().trim().to_owned()
}

pub struct Lab {
    pub root: PathBuf,
    network: String,
    containers: Vec<String>,
}

impl Lab {
    pub fn create(role: &str) -> Self {
        let root = env::var_os("SCHEDULER_TEST_BUILD_ROOT")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(env::var_os("HOME").expect("HOME or SCHEDULER_TEST_BUILD_ROOT"))
                    .join("dev/build/V-Scheduler")
            });
        let network = format!(
            "vs-{role}-{}",
            &uuid::Uuid::new_v4().simple().to_string()[..12]
        );
        let root = root.join(&network);
        fs::create_dir_all(&root).unwrap();
        fs::set_permissions(&root, Permissions::from_mode(0o700)).unwrap();
        docker(&["network", "create", "--internal", &network]);
        Self {
            root,
            network,
            containers: Vec::new(),
        }
    }

    pub fn private_file(&self, relative: &str, value: impl AsRef<[u8]>) -> PathBuf {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let path = self.root.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        File::options()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .unwrap()
            .write_all(value.as_ref())
            .unwrap();
        path
    }

    pub fn start(&mut self, role: &str, options: &[&str]) -> String {
        let name = format!("{}-{role}", self.network);
        let mut args = vec![
            "run",
            "--detach",
            "--pull",
            "never",
            "--name",
            &name,
            "--network",
            &self.network,
        ];
        args.extend_from_slice(options);
        self.containers.push(name.clone());
        docker(&args);
        name
    }

    pub fn ip(&self, container: &str) -> String {
        docker(&[
            "inspect",
            "--format",
            &format!(
                "{{{{(index .NetworkSettings.Networks \"{}\").IPAddress}}}}",
                self.network
            ),
            container,
        ])
    }

    pub async fn postgres(&mut self) -> (String, String) {
        let postgres =
            env::var("SCHEDULER_TEST_PG_IMAGE").unwrap_or_else(|_| "postgres:17-bookworm".into());
        let password = fixture_secret();
        let pg_env = self.private_file(
            "postgres.env",
            format!("POSTGRES_DB=test\nPOSTGRES_PASSWORD={password}\n"),
        );
        let database = self.start(
            "pg",
            &[
                "--network-alias",
                "pg",
                "--env-file",
                pg_env.to_str().unwrap(),
                &postgres,
            ],
        );
        tokio::time::timeout(Duration::from_secs(25), async {
            while !Command::new("docker")
                .args(["exec", &database, "pg_isready", "-U", "postgres"])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|status| status.success())
            {
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        })
        .await
        .expect("isolated PostgreSQL did not become ready");
        (database, password)
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        for name in self.containers.iter().rev() {
            let _ = Command::new("docker")
                .args(["rm", "-f", name])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
        let _ = Command::new("docker")
            .args(["network", "rm", &self.network])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        let _ = fs::remove_dir_all(&self.root);
    }
}

pub fn mount(path: &Path, destination: &str) -> String {
    format!("{}:{destination}", path.display())
}

pub async fn wait_status(client: &Client, url: &str, token: Option<&str>, expected: u16) {
    tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            let request = client.get(url);
            let request = match token {
                Some(token) => request.bearer_auth(token),
                None => request,
            };
            if request
                .send()
                .await
                .is_ok_and(|response| response.status().as_u16() == expected)
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{url} did not reach HTTP {expected}"));
}

pub fn fixture_secret() -> String {
    format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}
