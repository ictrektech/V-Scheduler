use anyhow::{Context, Result, ensure};
use regex::{Captures, Regex};
use serde_yaml::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    process::Command,
};

pub(super) fn render(
    source: &Path,
    target: &Path,
    version: &str,
    env_file: Option<&Path>,
) -> Result<()> {
    let mut text = fs::read_to_string(source)?.replace("__APP_VERSION__", version);
    if let Some(env_file) = env_file {
        text = render_compose(text, &fs::read_to_string(env_file)?);
    }
    fs::write(target, text)?;
    Ok(())
}

fn render_compose(text: String, env: &str) -> String {
    let variables: BTreeMap<_, _> = env
        .lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.split_once('='))
        .collect();
    let placeholders =
        Regex::new(r"\$\{([A-Z0-9_]+)(?::-[^}]*)?\}").expect("valid compose variable regex");
    placeholders
        .replace_all(&text, |captures: &Captures<'_>| {
            let variable = &captures[1];
            if variable.ends_with("_IMAGE") {
                variables
                    .get(variable)
                    .map_or_else(|| captures[0].to_owned(), |value| (*value).to_owned())
            } else {
                captures[0].to_owned()
            }
        })
        .into_owned()
}

fn archive_yaml(archive: &Path, file: &str) -> Result<Value> {
    let output = Command::new("tar")
        .arg("xOf")
        .arg(archive)
        .arg(file)
        .output()?;
    ensure!(output.status.success(), "Missing {file}");
    serde_yaml::from_slice(&output.stdout).with_context(|| format!("invalid YAML in {file}"))
}

pub(super) fn verify_service_images(archive: &Path) -> Result<()> {
    let mut compose = archive_yaml(archive, "docker-compose.yml")?;
    compose.apply_merge()?;
    for (name, service) in compose["services"]
        .as_mapping()
        .context("compose services are required")?
    {
        let image = service["image"]
            .as_str()
            .with_context(|| format!("missing service image for {name:?}"))?;
        verify_image_reference(image)?;
    }
    Ok(())
}

fn verify_image_reference(image: &str) -> Result<()> {
    ensure!(
        !image.contains("${"),
        "unrendered image variable remains in docker-compose.yml"
    );
    let registry = image.split_once('/').map_or("", |(host, _)| host);
    ensure!(
        registry.contains('.'),
        "docker-compose.yml contains short image reference"
    );
    Ok(())
}

pub(super) fn verify_manifest(archive: &Path, base_path: &str) -> Result<()> {
    let manifest = archive_yaml(archive, "manifest.yml")?;
    validate_manifest(&manifest, base_path, |file| archive_yaml(archive, file))
}

fn validate_manifest(
    manifest: &Value,
    base_path: &str,
    mut project_compose: impl FnMut(&str) -> Result<Value>,
) -> Result<()> {
    if let Some(projects) = manifest["projects"].as_sequence() {
        for project in projects {
            let name = project["name"].as_str().context("missing project name")?;
            let file = format!("projects/{name}/docker-compose.yml");
            let compose = project_compose(&file)?;
            ensure!(
                compose["services"]
                    .as_mapping()
                    .is_some_and(|services| !services.is_empty()),
                "No services in {file}"
            );
        }
    }
    ensure!(
        manifest["category"] == serde_yaml::to_value(["system"])?,
        "V-Scheduler must use the VOS-supported system category"
    );
    let profiles = manifest["profiles"]
        .as_sequence()
        .context("missing hardware profile")?;
    let names: BTreeSet<_> = profiles
        .iter()
        .map(|profile| profile["name"].as_str().context("profile name is required"))
        .collect::<Result<_>>()?;
    ensure!(
        names
            == BTreeSet::from([
                "amd-cuda",
                "arm-cuda",
                "amd-cpu",
                "arm-cpu",
                "jetson-orin",
                "jetson-thor",
                "dgx-spark"
            ]),
        "missing hardware profile"
    );
    ensure!(
        profiles.iter().all(|profile| profile["description"]
            .as_mapping()
            .is_some_and(|value| !value.is_empty())),
        "profile description is required by VOS"
    );
    ensure!(
        manifest["frontend"]["enabled"].as_bool() == Some(true),
        "manifest.yml frontend.enabled must be true"
    );
    ensure!(
        manifest["frontend"]["basePath"].as_str() == Some(base_path),
        "unexpected frontend.basePath"
    );
    ensure!(
        manifest["icon"].as_str() == Some("icon.png"),
        "manifest.yml must declare icon.png"
    );
    ensure!(
        manifest["require-profiles"].as_bool() == Some(true),
        "manifest.yml must require at least one profile"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_unrendered_and_short_service_images() {
        assert!(verify_image_reference("registry.example/app:v1").is_ok());
        assert!(
            verify_image_reference("${V_SCHEDULER_ARM_IMAGE:-registry.example/app:v1}").is_err()
        );
        assert!(verify_image_reference("${V_SCHEDULER_ARM_IMAGE}").is_err());
        assert!(verify_image_reference("alpine:3").is_err());
    }

    #[test]
    fn renders_compose_images_only() {
        let source = "image: ${V_SCHEDULER_ARM_IMAGE:-fallback}\nport: ${VOS_PORT:-5432}\nhelper: ${OTHER_IMAGE}";
        let rendered = render_compose(
            source.to_owned(),
            "V_SCHEDULER_ARM_IMAGE=registry.example/scheduler:arm\n",
        );
        assert_eq!(
            rendered,
            "image: registry.example/scheduler:arm\nport: ${VOS_PORT:-5432}\nhelper: ${OTHER_IMAGE}"
        );
    }

    #[test]
    fn checks_manifest_profiles_and_project_files() {
        let manifest: Value =
            serde_yaml::from_str(include_str!("../../../src/manifest.yml")).unwrap();
        let base = "/app/com.ictrek.v-scheduler";
        let services: Value = serde_yaml::from_str("services: {test: {image: test}}").unwrap();
        assert!(validate_manifest(&manifest, base, |_| Ok(services.clone())).is_ok());
        let result = validate_manifest(&manifest, base, |file| {
            ensure!(file != "projects/etcd/docker-compose.yml", "Missing {file}");
            Ok(services.clone())
        });
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("Missing projects/etcd/docker-compose.yml")
        );
        assert!(validate_manifest(&manifest, "/wrong-app", |_| Ok(services.clone())).is_err());
        let mut invalid = manifest;
        invalid["profiles"].as_sequence_mut().unwrap().pop();
        assert!(validate_manifest(&invalid, base, |_| Ok(services.clone())).is_err());
    }
}
