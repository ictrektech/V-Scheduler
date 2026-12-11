use std::{path::PathBuf, process::Stdio, time::Duration};

use anyhow::{Context, Result};
use serde_json::{Value, json};
use tokio::{
    process::{Child, Command},
    sync::watch,
};

pub const ORIGIN: &str = "http://127.0.0.1:38124";

pub fn enabled() -> bool {
    std::env::var("SCHEDULER_EMBEDDED_IMAGE_HUB").as_deref() == Ok("true")
}

pub struct Supervisor {
    shutdown: watch::Sender<bool>,
    task: tokio::task::JoinHandle<()>,
}

impl Supervisor {
    pub async fn stop(self) {
        let _ = self.shutdown.send(true);
        let _ = self.task.await;
    }
}

struct RegistryConfig {
    binary: PathBuf,
    file: PathBuf,
    storage: PathBuf,
    port: u16,
    log_level: String,
}

impl RegistryConfig {
    fn load() -> Result<Self> {
        fn setting(name: &str, fallback: &str) -> String {
            std::env::var(name)
                .ok()
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| fallback.to_owned())
        }

        let port = setting("VOS_IMAGE_HUB_REGISTRY_PORT", "19913")
            .parse::<u16>()
            .context("invalid Image Hub registry port")?;
        anyhow::ensure!(port > 0, "invalid Image Hub registry port");
        Ok(Self {
            binary: setting("VOS_IMAGE_HUB_REGISTRY_BIN", "/usr/local/bin/registry").into(),
            file: setting("VOS_IMAGE_HUB_REGISTRY_CONFIG", "/etc/image-hub/registry-config.yml").into(),
            storage: setting("VOS_IMAGE_HUB_REGISTRY_STORAGE_DIR", "/var/lib/registry").into(),
            port,
            log_level: setting("VOS_IMAGE_HUB_LOG_LEVEL", "info"),
        })
    }

    fn document(&self) -> Value {
        json!({
            "version": "0.1",
            "log": {"level": self.log_level},
            "storage": {
                "filesystem": {"rootdirectory": self.storage},
                "delete": {"enabled": true}
            },
            "http": {"addr": format!("0.0.0.0:{}", self.port)}
        })
    }

    async fn launch(&self) -> Result<Child> {
        if let Some(parent) = self.file.parent().filter(|parent| !parent.as_os_str().is_empty()) {
            tokio::fs::create_dir_all(parent).await?;
        }
        tokio::fs::create_dir_all(&self.storage).await?;
        // The registry reads YAML and accepts its JSON subset. Serializing avoids
        // interpreting values such as storage paths and log levels as YAML.
        tokio::fs::write(&self.file, serde_json::to_vec(&self.document())?).await?;
        child(&self.binary)
            .arg("serve")
            .arg(&self.file)
            .spawn()
            .context("could not start image registry")
    }

    async fn wait_ready(&self, client: &reqwest::Client) {
        let url = format!("http://127.0.0.1:{}/v2/", self.port);
        let wait = async {
            loop {
                if client.get(&url).send().await.is_ok_and(|response| response.status().is_success()) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        };
        if tokio::time::timeout(Duration::from_secs(15), wait).await.is_err() {
            eprintln!("Image registry is not ready; starting Image Hub to report its health");
        }
    }
}

fn child(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut command = Command::new(program);
    command
        .env_remove("SCHEDULER_PGV_BOOTSTRAP_PASSWORD")
        .kill_on_drop(true)
        .stdin(Stdio::null());
    command
}

async fn terminate(child: &mut Child) {
    // An unreaped child retains its PID, so this signal cannot hit a reused PID.
    if let Some(pid) = child.id() {
        unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) };
    }
    if tokio::time::timeout(Duration::from_secs(3), child.wait()).await.is_err() {
        let _ = child.kill().await;
    }
}

pub fn start() -> Option<Supervisor> {
    if !enabled() {
        return None;
    }
    let (shutdown, mut stop) = watch::channel(false);
    let task = tokio::spawn(async move {
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(1))
            .build()
            .expect("local image registry readiness client");
        loop {
            if let Err(error) = supervise(&client, &mut stop).await {
                eprintln!("Image Hub runtime: {error:#}");
            }
            if *stop.borrow() {
                break;
            }
            tokio::select! {
                _ = stop.changed() => break,
                _ = tokio::time::sleep(Duration::from_secs(5)) => {}
            }
        }
    });
    Some(Supervisor { shutdown, task })
}

async fn supervise(client: &reqwest::Client, stop: &mut watch::Receiver<bool>) -> Result<()> {
    let config = RegistryConfig::load()?;
    let mut registry = config.launch().await?;
    tokio::select! {
        _ = stop.changed() => {
            terminate(&mut registry).await;
            return Ok(());
        }
        result = registry.wait() => anyhow::bail!("image registry exited before readiness ({})", result?),
        _ = config.wait_ready(client) => {}
    }
    let manager = child("/usr/local/bin/image-hub")
        .args(["--port", "38124", "--frontend-dir", "/opt/v-scheduler/image-hub-ui",
               "--data-dir", "/var/lib/image-hub"])
        .env("VOS_IMAGE_HUB_BIND_ADDRESS", "127.0.0.1")
        .spawn();
    let mut manager = match manager {
        Ok(manager) => manager,
        Err(error) => {
            terminate(&mut registry).await;
            return Err(error).context("could not start Image Hub");
        }
    };
    let result = tokio::select! {
        _ = stop.changed() => Ok(()),
        status = registry.wait() => Err(anyhow::anyhow!("image registry exited ({status:?})")),
        status = manager.wait() => Err(anyhow::anyhow!("Image Hub exited ({status:?})")),
    };
    tokio::join!(terminate(&mut manager), terminate(&mut registry));
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_config_retains_storage_port_and_delete_support() {
        let config = RegistryConfig {
            binary: "/usr/local/bin/registry".into(),
            file: "/etc/image-hub/registry-config.yml".into(),
            storage: "/data/image registry".into(),
            port: 36113,
            log_level: "warn".into(),
        };
        let doc = config.document();
        assert_eq!(doc["http"]["addr"], "0.0.0.0:36113");
        assert_eq!(doc["storage"]["filesystem"]["rootdirectory"], "/data/image registry");
        assert_eq!(doc["storage"]["delete"]["enabled"], true);
        assert_eq!(doc["log"]["level"], "warn");
    }
}
