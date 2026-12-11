use anyhow::{Context, Result, bail, ensure};
use std::{fs, path::Path, process::Command};

pub(super) const USAGE: &str = "Usage: ictrek.app/scripts/update_version.sh [patch|minor|major]";

fn next_version(version: &str, part: &str) -> Result<String> {
    let mut original = version.split('.');
    let mut parts = [0_u64; 3];
    for value in &mut parts {
        let field = original.next().context("Invalid VERSION.")?;
        ensure!(
            field.bytes().all(|b| b.is_ascii_digit()) && (!field.starts_with('0') || field == "0"),
            "Invalid VERSION."
        );
        *value = field.parse().context("Invalid VERSION.")?;
    }
    ensure!(original.next().is_none(), "Invalid VERSION.");
    let index = match part {
        "major" => 0,
        "minor" => 1,
        "patch" => 2,
        _ => bail!("{USAGE}"),
    };
    parts[index] = parts[index].checked_add(1).context("VERSION overflow.")?;
    parts[index + 1..].fill(0);
    Ok(format!("{}.{}.{}", parts[0], parts[1], parts[2]))
}

fn git(app: &Path, args: &[&str]) -> Command {
    let mut command = Command::new("git");
    command.arg("-C").arg(app).args(args);
    command
}

fn read_git(app: &Path, args: &[&str], context: &str) -> Result<String> {
    let output = git(app, args)
        .output()
        .with_context(|| context.to_owned())?;
    ensure!(output.status.success(), "{context}");
    Ok(String::from_utf8(output.stdout)?)
}

fn run_git(app: &Path, args: &[&str], context: &str) -> Result<()> {
    ensure!(
        git(app, args)
            .status()
            .with_context(|| context.to_owned())?
            .success(),
        "{context}"
    );
    Ok(())
}

pub(super) fn publish(app: &Path, part: &str) -> Result<()> {
    if matches!(part, "-h" | "--help") {
        println!("{USAGE}");
        return Ok(());
    }
    ensure!(matches!(part, "major" | "minor" | "patch"), "{USAGE}");
    ensure!(
        read_git(app, &["status", "--porcelain"], "Cannot check Git status.")?.is_empty(),
        "Commit all code changes before releasing."
    );
    let branch = read_git(
        app,
        &["branch", "--show-current"],
        "Cannot detect release branch.",
    )?;
    let branch = branch.trim();
    ensure!(!branch.is_empty(), "Release requires a named branch.");

    let path = app.join("VERSION");
    let current: String = fs::read_to_string(&path)?
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect();
    let version = next_version(&current, part)?;
    let trigger = format!("vos-v-scheduler-v{version}");
    let public = format!("v{version}");
    for tag in [&trigger, &public] {
        let reference = format!("refs/tags/{tag}");
        let output = git(app, &["show-ref", "--verify", "--quiet", &reference]).status()?;
        if output.success() {
            bail!("Tag already exists: {tag}");
        }
        ensure!(
            output.code() == Some(1),
            "Cannot verify local release tag {tag}"
        );
    }
    let remote = read_git(
        app,
        &["ls-remote", "--tags", "origin"],
        "Cannot verify remote release tags.",
    )?;
    for tag in [&trigger, &public] {
        let reference = format!("refs/tags/{tag}");
        ensure!(
            !remote
                .lines()
                .any(|row| row.split_ascii_whitespace().nth(1) == Some(reference.as_str())),
            "Remote tag already exists: {tag}"
        );
    }

    fs::write(path, format!("{version}\n"))?;
    run_git(app, &["add", "--", "VERSION"], "Cannot stage VERSION.")?;
    run_git(
        app,
        &[
            "commit",
            "-m",
            &format!("chore: release VOS v-scheduler {version}"),
        ],
        "Cannot create version commit.",
    )?;
    run_git(app, &["tag", &trigger], "Cannot create VOS trigger tag.")?;
    run_git(
        app,
        &["push", "--atomic", "origin", branch, &trigger],
        "Push failed; retain the prepared commit/tag and retry that push, without bumping again.",
    )?;
    println!(
        "Pushed {trigger}; check GitHub Actions and release v{version} for publication results."
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bumps_semantic_versions_and_rejects_bad_input() {
        assert_eq!(next_version("0.0.194", "patch").unwrap(), "0.0.195");
        assert_eq!(next_version("1.2.9", "minor").unwrap(), "1.3.0");
        assert_eq!(next_version("1.2.9", "major").unwrap(), "2.0.0");
        for malformed in [
            "", "1.2", "1.2.3.4", "01.2.3", "+1.2.3", "v1.2.3", "1.2.3-rc",
        ] {
            assert!(next_version(malformed, "patch").is_err(), "{malformed}");
        }
        assert!(next_version("1.2.18446744073709551615", "patch").is_err());
    }
}
