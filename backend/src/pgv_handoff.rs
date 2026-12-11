//! One-use handoff for a legacy PGV installation with a different password.
use std::{
    fs::OpenOptions,
    io::Write,
    os::unix::fs::OpenOptionsExt,
    path::PathBuf,
    process::{Command, Stdio},
};

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

fn docker(args: &[&str]) -> Result<Vec<u8>> {
    let output = Command::new("docker")
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .context("could not run Docker on the VOS host")?;
    ensure!(output.status.success(), "Docker could not inspect the installed service");
    Ok(output.stdout)
}

fn require_container<'a>(names: &'a str, prefix: &str, matches: impl Fn(&str) -> bool) -> Result<&'a str> {
    let mut found = names.lines().filter(|name| name.starts_with(prefix) && matches(name));
    let container = found.next().context("expected a running VOS service")?;
    ensure!(found.next().is_none(), "multiple active installations found");
    Ok(container)
}

pub fn run() -> Result<()> {
    let names = String::from_utf8(docker(&["ps", "--format", "{{.Names}}"])?)?;
    let controller = require_container(&names, "vos-app-com-ictrek-v-scheduler-", |name| {
        name.rsplit_once("-controller-").is_some_and(|(_, service)| service.ends_with("-1"))
    })?;
    let mounts: Value = serde_json::from_slice(&docker(&[
        "inspect", "--format", "{{json .Mounts}}", controller,
    ])?).context("invalid Docker mounts")?;
    let mount = mounts.as_array().and_then(|rows| {
        rows.iter().find(|row| row["Destination"] == "/config" && row["Type"] == "bind")
    }).context("Scheduler has no protected /config App Storage bind mount")?;
    let directory = PathBuf::from(mount["Source"].as_str().context("missing Scheduler App Storage source")?);
    ensure!(directory.is_absolute(), "invalid Scheduler App Storage path");
    if directory.join("database.env").try_exists()? {
        println!("V-Scheduler database is already configured; no handoff needed");
        return Ok(());
    }

    let pgv = require_container(&names, "vos-app-com-ictrek-pgv-", |name| {
        name.ends_with("-ictrek-pgv-arm-1") || name.ends_with("-ictrek-pgv-amd-1")
    })?;
    let env: Vec<String> = serde_json::from_slice(&docker(&[
        "inspect", "--format", "{{json .Config.Env}}", pgv,
    ])?).context("invalid PGV runtime environment")?;
    let read = |key: &str| {
        env.iter().filter_map(|item| item.split_once('='))
            .find_map(|(name, value)| (name == key && !value.is_empty()).then_some(value))
            .with_context(|| format!("PGV does not define {key}"))
    };
    let payload = serde_json::to_vec(&json!({
        "POSTGRES_SUPERUSER": read("POSTGRES_USER")?,
        "POSTGRES_PASSWORD": read("POSTGRES_PASSWORD")?,
        "POSTGRES_DB": read("POSTGRES_DB")?,
    }))?;

    // Publish atomically without overwriting a pre-existing handoff or link.
    let destination = directory.join("pgv-bootstrap.json");
    let temporary = directory.join(format!(".pgv-bootstrap-{}", uuid::Uuid::new_v4()));
    let mut file = OpenOptions::new().write(true).create_new(true).mode(0o600)
        .open(&temporary).context("run as an administrator on the VOS host")?;
    let outcome = (|| -> Result<()> {
        file.write_all(&payload)?;
        file.sync_all()?;
        std::fs::hard_link(&temporary, &destination)
            .context("could not publish PGV handoff; check for an existing handoff")?;
        Ok(())
    })();
    let cleanup = std::fs::remove_file(&temporary);
    outcome?;
    cleanup?;
    println!("PGV handoff prepared in protected App Storage; open V-Scheduler in VOS to finish setup");
    Ok(())
}
