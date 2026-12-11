use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use std::{
    env, fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

const TRIGGER: &str = "vos-v-scheduler-v";

fn version(value: &str) -> Result<&str> {
    let version = value.strip_prefix(TRIGGER).unwrap_or(value);
    ensure!(
        version.split('.').count() == 3
            && version.split('.').all(|component| {
                component == "0"
                    || (component.starts_with(|c: char| matches!(c, '1'..='9'))
                        && component.bytes().all(|byte| byte.is_ascii_digit()))
            }),
        "invalid V-Scheduler release version"
    );
    Ok(version)
}

fn command(repo: &Path, name: &str) -> Command {
    let mut command = Command::new(name);
    command.current_dir(repo);
    command
}

fn capture(command: &mut Command, action: &str) -> Result<String> {
    let output = command
        .stderr(Stdio::inherit())
        .output()
        .with_context(|| action.to_owned())?;
    ensure!(output.status.success(), "{action}: {}", output.status);
    String::from_utf8(output.stdout).with_context(|| action.to_owned())
}

fn run(command: &mut Command, action: &str) -> Result<()> {
    let status = command.status().with_context(|| action.to_owned())?;
    ensure!(status.success(), "{action}: {status}");
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PublishedRelease {
    tag_name: String,
    published_at: Option<String>,
}

pub(super) fn publish(repo: &Path, trigger: &str) -> Result<()> {
    let version = version(trigger)?;
    ensure!(
        trigger.starts_with(TRIGGER),
        "expected the VOS release trigger tag"
    );
    let git = || command(repo, "git");
    let gh = || command(repo, "gh");
    let public = format!("v{version}");
    let reference = format!("refs/tags/{public}");
    let package = format!("ictrek.app/dist/v_scheduler_{version}_pull.tar");
    ensure!(
        repo.join(&package).is_file(),
        "release pull package is missing"
    );

    let head = capture(git().args(["rev-parse", "HEAD"]), "read release checkout")?;
    let current = capture(
        git().args(["rev-parse", &format!("{trigger}^{{commit}}")]),
        "verify release trigger",
    )?;
    ensure!(
        head.trim() == current.trim(),
        "release trigger does not match checkout"
    );
    let releases = capture(
        gh().args([
            "release",
            "list",
            "--limit",
            "100",
            "--json",
            "tagName,publishedAt",
        ]),
        "list GitHub releases",
    )?;
    let previous = serde_json::from_str::<Vec<PublishedRelease>>(&releases)?
        .into_iter()
        .filter(|release| {
            release.tag_name != public
                && release.published_at.is_some()
                && (release.tag_name.starts_with('v') || release.tag_name.starts_with(TRIGGER))
        })
        .max_by(|left, right| left.published_at.cmp(&right.published_at));
    let mut notes = tempfile::NamedTempFile::new()?;
    writeln!(
        notes,
        "Pull-mode VOS app package for com.ictrek.v-scheduler.\n"
    )?;
    let log = if let Some(release) = previous {
        writeln!(notes, "Changes since {}:", release.tag_name)?;
        capture(
            git().args([
                "log",
                "--no-merges",
                "--pretty=- %s (%h)",
                "--end-of-options",
                &format!("{}..{trigger}", release.tag_name),
            ]),
            "read release changes",
        )?
    } else {
        writeln!(notes, "Initial VOS package release.")?;
        capture(
            git().args(["log", "--no-merges", "--pretty=- %s (%h)", "-20", trigger]),
            "read release history",
        )?
    };
    write!(notes, "{log}")?;
    notes.flush()?;

    let remote = git()
        .args(["ls-remote", "--exit-code", "--tags", "origin", &reference])
        .output()?;
    match remote.status.code() {
        Some(0) => {
            let expected = capture(
                git().args(["rev-list", "-n", "1", &reference]),
                "verify existing GitHub release tag",
            )?;
            ensure!(
                expected.trim() == head.trim(),
                "GitHub release tag refers to a different commit"
            );
        }
        Some(2) => {
            run(
                git().args(["tag", &public, "HEAD"]),
                "create GitHub release tag",
            )?;
            run(
                git().args(["push", "origin", &reference]),
                "push GitHub release tag",
            )?;
        }
        _ => bail!("could not verify GitHub release tag"),
    }
    run(
        gh().args([
            "release",
            "create",
            &public,
            &package,
            "--verify-tag",
            "--latest",
            "--title",
            &public,
            "--notes-file",
        ])
        .arg(notes.path()),
        "publish GitHub release",
    )
}

pub(super) fn publish_store_package(repo: &Path, requested: &str) -> Result<()> {
    let version = version(requested)?;
    let app = repo.canonicalize()?.join("ictrek.app");
    let dist = app.join("dist");
    fs::create_dir_all(&dist)?;
    run(
        command(repo, "gh")
            .args([
                "release",
                "download",
                &format!("v{version}"),
                "--pattern",
                &format!("v_scheduler_{version}_pull.tar"),
                "--dir",
            ])
            .arg(&dist),
        "download GitHub pull-mode package",
    )?;
    crate::appstore::publish(&app, version)
}

pub(super) fn write_feishu_credentials() -> Result<()> {
    let home = env::var_os("HOME").context("HOME is required")?;
    let value = serde_json::json!({
        "feishu_app_id": env::var("FEISHU_APP_ID").context("FEISHU_APP_ID is required")?,
        "feishu_app_secret": env::var("FEISHU_APP_SECRET").context("FEISHU_APP_SECRET is required")?,
    });
    let mut config = tempfile::NamedTempFile::new_in(&home)?;
    serde_json::to_writer(config.as_file_mut(), &value)?;
    config.persist(Path::new(&home).join(".feishu.components.json"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_inputs_resolve_to_a_strict_version() {
        assert_eq!(version("vos-v-scheduler-v0.0.195").unwrap(), "0.0.195");
        assert_eq!(version("0.0.195").unwrap(), "0.0.195");
        for invalid in ["v0.0.195", "0.0.195-rc", "01.0.195", "main", "0.0.0.1"] {
            assert!(version(invalid).is_err());
        }
    }
}
