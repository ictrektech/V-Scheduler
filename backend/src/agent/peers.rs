//! A paired worker belongs to the installed application, not to an installer process.
//! Each pairing has its own durable session, task journal and exclusive process lock.
use super::{Config, EnrollmentIdentity, Journal, JournalFile};
use anyhow::{Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::{self, File},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::process::{Child, Command};

fn private(path: &Path) -> Result<Vec<u8>> {
    let m = fs::symlink_metadata(path)?;
    ensure!(
        m.is_file() && m.permissions().mode() & 0o077 == 0,
        "expected private worker file"
    );
    Ok(fs::read(path)?)
}

fn validate(dir: &Path) -> Result<PathBuf> {
    let path = dir.join("agent.json");
    let cfg: Config = serde_json::from_slice(&private(&path)?)?;
    ensure!(
        dir.file_name() == Some(cfg.node_id.as_ref()) && !cfg.node_id.is_empty(),
        "worker ID mismatch"
    );
    ensure!(
        cfg.journal == dir.join("journal.json"),
        "worker journal outside pairing directory"
    );
    let journal: Journal = serde_json::from_slice::<JournalFile>(&private(&cfg.journal)?)?.into();
    ensure!(!journal.session_id.is_empty(), "worker session missing");
    let ticket = cfg
        .enrollment_token
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("missing enrollment"))?;
    let identity: EnrollmentIdentity =
        serde_json::from_slice(&private(&dir.join("journal.identity.json"))?)?;
    ensure!(
        identity.registered
            && identity.enrollment_hash == format!("{:x}", Sha256::digest(ticket.as_bytes())),
        "worker identity mismatch"
    );
    Ok(path)
}

fn acquire(dir: &Path) -> Result<File> {
    let lock = File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(dir.join("agent.lock"))?;
    lock.try_lock()?;
    Ok(lock)
}

pub(crate) async fn run(dir: PathBuf) -> Result<()> {
    let _lock = acquire(&dir)?;
    super::run(validate(&dir)?).await
}

fn launch(dir: &Path) -> Result<Child> {
    // Do not start another worker during a rolling upgrade. The child also
    // acquires this lock before opening its journal to close the spawn race.
    let _ = validate(dir)?;
    drop(acquire(dir)?);
    Ok(Command::new(std::env::current_exe()?)
        .arg("peer-agent")
        .arg("--directory")
        .arg(dir)
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .spawn()?)
}

pub(crate) fn supervise(config: &Path) {
    if std::env::var("SCHEDULER_EMBEDDED_AGENT").as_deref() != Ok("true") {
        return;
    }
    let root = config.with_file_name("peer-agents");
    tokio::spawn(async move {
        let mut workers: HashMap<PathBuf, Child> = HashMap::new();
        let mut failed = std::collections::HashSet::new();
        loop {
            workers.retain(|dir, child| match child.try_wait() {
                Ok(Some(_)) => {
                    eprintln!("Paired worker exited, retrying {}", dir.display());
                    false
                }
                _ => true,
            });
            if let Ok(entries) = fs::read_dir(&root) {
                for entry in entries.flatten() {
                    let dir = entry.path();
                    if !entry.file_type().is_ok_and(|t| t.is_dir())
                        || entry.file_name().as_encoded_bytes().starts_with(b".")
                        || workers.contains_key(&dir)
                    {
                        continue;
                    }
                    match launch(&dir) {
                        Ok(child) => {
                            failed.remove(&dir);
                            workers.insert(dir, child);
                        }
                        Err(_) if failed.insert(dir.clone()) => {
                            eprintln!(
                                "Cannot start paired worker at {}: check ownership, identity and journal",
                                dir.display()
                            );
                        }
                        Err(_) => {}
                    }
                }
            }
            tokio::time::sleep(Duration::from_secs(3)).await;
        }
    });
}

// Migrate an already approved idle standalone agent, never create a new identity.
pub(crate) fn import(source: &Path, root: &Path) -> Result<()> {
    let mut value: serde_json::Value = serde_json::from_slice(&private(source)?)?;
    let cfg: Config = serde_json::from_value(value.clone())?;
    ensure!(
        !cfg.node_id.is_empty()
            && cfg
                .node_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-.:".contains(&b))
            && !cfg.node_id.starts_with('.'),
        "invalid node ID"
    );
    let journal = source.with_file_name("journal.json");
    let state: Journal = serde_json::from_slice::<JournalFile>(&private(&journal)?)?.into();
    ensure!(state.commands.is_empty(), "worker has unfinished commands");
    let dest = root.join(&cfg.node_id);
    ensure!(!dest.try_exists()?, "pairing already exists");
    let staging = root
        .join(format!(".{}", uuid::Uuid::new_v4()))
        .join(&cfg.node_id);
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&staging)?;
    let result = (|| -> Result<()> {
        let mut write = |dir: &Path| -> Result<()> {
            value["journal"] = serde_json::json!(dir.join("journal.json"));
            crate::local::write_private(&staging.join("agent.json"), &value)
        };
        for file in ["journal.json", "journal.identity.json"] {
            let bytes = private(&source.with_file_name(file))?;
            crate::local::write_private(&staging.join(file), &serde_json::from_slice(&bytes)?)?;
        }
        write(&staging)?;
        validate(&staging)?;
        write(&dest)?;
        File::open(&staging)?.sync_all()?;
        fs::rename(&staging, &dest)?;
        File::open(root)?.sync_all()?;
        Ok(())
    })();
    let _ = fs::remove_dir_all(staging.parent().unwrap());
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn paired_session_survives_migration_and_rejects_duplicate_owners() {
        let base = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        fs::create_dir(&base).unwrap();
        let source = base.join("agent.json");
        let root = base.join("peers");
        let ticket = "t".repeat(48);
        let write = crate::local::write_private;
        write(&source, &json!({"node_id":"worker","controller":"https://controller/scheduler/api/v1","journal":"/old/journal.json","executors":[],"enrollment_token":ticket})).unwrap();
        write(
            &base.join("journal.json"),
            &json!({"session_id":"persisted","command":null}),
        )
        .unwrap();
        assert!(import(&source, &root).is_err());
        assert!(!root.join("worker").exists());
        write(&base.join("journal.identity.json"), &json!({"enrollment_hash":format!("{:x}",Sha256::digest(ticket.as_bytes())),"registered":true,"token":"w".repeat(48)})).unwrap();
        import(&source, &root).unwrap();
        let dir = root.join("worker");
        assert!(import(&source, &root).is_err());
        let config: Config =
            serde_json::from_slice(&private(&validate(&dir).unwrap()).unwrap()).unwrap();
        assert_eq!(config.journal, dir.join("journal.json"));
        assert_eq!(
            super::super::JournalStore::open(&config.journal)
                .unwrap()
                .session_id(),
            "persisted"
        );
        let owner = acquire(&dir).unwrap();
        assert!(acquire(&dir).is_err());
        drop(owner);
        assert!(acquire(&dir).is_ok());
        fs::remove_file(dir.join("journal.json")).unwrap();
        assert!(validate(&dir).is_err());
        fs::remove_dir_all(base).unwrap();
    }
}
