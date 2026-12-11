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

fn git(app: &Path, args: &[&str], capture: bool) -> Result<(Option<i32>, String)> {
    let mut command = Command::new("git");
    command.arg("-C").arg(app).args(args);
    if capture {
        let output = command.output()?;
        Ok((output.status.code(), String::from_utf8(output.stdout)?))
    } else {
        Ok((command.status()?.code(), String::new()))
    }
}

pub(super) fn publish(app: &Path, part: &str) -> Result<()> {
    publish_with_git(app, part, |args, capture| git(app, args, capture))
}

fn checked_git(
    git: &mut impl FnMut(&[&str], bool) -> Result<(Option<i32>, String)>,
    args: &[&str],
    capture: bool,
    context: &str,
) -> Result<String> {
    let (code, stdout) = git(args, capture).with_context(|| context.to_owned())?;
    ensure!(code == Some(0), "{context}");
    Ok(stdout)
}

fn publish_with_git(
    app: &Path,
    part: &str,
    mut git: impl FnMut(&[&str], bool) -> Result<(Option<i32>, String)>,
) -> Result<()> {
    if matches!(part, "-h" | "--help") {
        println!("{USAGE}");
        return Ok(());
    }
    ensure!(matches!(part, "major" | "minor" | "patch"), "{USAGE}");
    ensure!(
        checked_git(
            &mut git,
            &["status", "--porcelain"],
            true,
            "Cannot check Git status."
        )?
        .is_empty(),
        "Commit all code changes before releasing."
    );
    let branch = checked_git(
        &mut git,
        &["branch", "--show-current"],
        true,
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
        let (code, _) = git(&["show-ref", "--verify", "--quiet", &reference], false)?;
        if code == Some(0) {
            bail!("Tag already exists: {tag}");
        }
        ensure!(code == Some(1), "Cannot verify local release tag {tag}");
    }
    let remote = checked_git(
        &mut git,
        &["ls-remote", "--tags", "origin"],
        true,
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
    checked_git(
        &mut git,
        &["add", "--", "VERSION"],
        false,
        "Cannot stage VERSION.",
    )?;
    checked_git(
        &mut git,
        &[
            "commit",
            "-m",
            &format!("chore: release VOS v-scheduler {version}"),
        ],
        false,
        "Cannot create version commit.",
    )?;
    checked_git(
        &mut git,
        &["tag", &trigger],
        false,
        "Cannot create VOS trigger tag.",
    )?;
    checked_git(
        &mut git,
        &["push", "--atomic", "origin", branch, &trigger],
        false,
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

    #[test]
    fn publishes_only_the_trigger_tag_and_leaves_a_failed_push_ready_to_retry() {
        for scenario in [
            "success",
            "dirty",
            "local-tag",
            "remote-public-tag",
            "network-failure",
            "push-failure",
        ] {
            let build = std::env::var_os("TMPDIR")
                .or_else(|| std::env::var_os("RUNNER_TEMP"))
                .unwrap_or_else(|| {
                    Path::new(&std::env::var_os("HOME").expect("HOME, TMPDIR or RUNNER_TEMP"))
                        .join("dev/build/V-Scheduler")
                        .into_os_string()
                });
            fs::create_dir_all(&build).unwrap();
            let app = tempfile::tempdir_in(build).unwrap();
            let version = app.path().join("VERSION");
            fs::write(&version, "0.0.0\n").unwrap();
            let mut calls = Vec::new();
            let result = publish_with_git(app.path(), "patch", |args, capture| {
                calls.push(args.iter().map(|arg| (*arg).to_owned()).collect::<Vec<_>>());
                let (code, output) = match (args[0], scenario) {
                    ("status", "dirty") => (0, "?? pending.txt\n"),
                    ("branch", _) => (0, "main\n"),
                    ("show-ref", "local-tag") => (0, ""),
                    ("show-ref", _) => (1, ""),
                    ("ls-remote", "network-failure") => (128, ""),
                    ("ls-remote", "remote-public-tag") => (0, "abc\trefs/tags/v0.0.1\n"),
                    ("push", "push-failure") => (1, ""),
                    _ => (0, ""),
                };
                assert_eq!(
                    capture,
                    matches!(args[0], "status" | "branch" | "ls-remote")
                );
                Ok((Some(code), output.to_owned()))
            });
            let version = fs::read_to_string(version).unwrap();
            if matches!(scenario, "success" | "push-failure") {
                assert_eq!(version, "0.0.1\n");
                assert_eq!(
                    calls.last().unwrap(),
                    &[
                        "push",
                        "--atomic",
                        "origin",
                        "main",
                        "vos-v-scheduler-v0.0.1"
                    ]
                );
                assert_eq!(calls[calls.len() - 2], ["tag", "vos-v-scheduler-v0.0.1"]);
            } else {
                assert_eq!(version, "0.0.0\n");
                assert!(
                    !calls
                        .iter()
                        .any(|args| matches!(args[0].as_str(), "add" | "commit" | "tag" | "push"))
                );
            }
            assert_eq!(
                result.is_ok(),
                scenario == "success",
                "{scenario}: {result:?}"
            );
            if scenario == "push-failure" {
                assert!(
                    result
                        .unwrap_err()
                        .to_string()
                        .contains("without bumping again")
                );
            }
        }
    }
}
