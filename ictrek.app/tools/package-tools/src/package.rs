use crate::{GITHUB_API, feishu, is_version, resolve_dependencies, template};
use anyhow::{Context, Result, bail, ensure};
use serde_yaml::Value;
use std::{collections::BTreeSet, env, ffi::OsString, fs, path::Path, process::Command};

const ENTRY: &str = "./app/com.ictrek.v-scheduler/";
const FRONTEND: &str = "/app/com.ictrek.v-scheduler";
const HASH_ROUTE: &str = "#/app/app-drawer/com.ictrek.v-scheduler/v-scheduler";
const PAGES: [&str; 12] = [
    "overview",
    "models",
    "inference",
    "playground",
    "model-hub",
    "image-hub",
    "resources",
    "auto",
    "nodes",
    "backup",
    "logs",
    "api",
];
const FILES: [&str; 9] = [
    ".env",
    "manifest.yml",
    "docker-compose.yml",
    "configs.yml",
    "routers.yml",
    "icon.png",
    "README.zh-CN.md",
    "README.en.md",
    "README.zh-TW.md",
];
const PROJECTS: [&str; 6] = [
    "etcd",
    "postgres-ha",
    "haproxy",
    "temporal",
    "keepalived",
    "scheduler-app-backend",
];

fn tar_output(args: &[&str], archive: &Path, member: Option<&str>) -> Result<String> {
    let mut command = Command::new("tar");
    command.args(args).arg(archive).args(member);
    let result = command.output().context("run tar")?;
    ensure!(result.status.success(), "cannot read package archive");
    Ok(String::from_utf8(result.stdout)?)
}

fn archive(folder: &Path, output: &Path, mode: &str, members: &[&str]) -> Result<()> {
    let status = Command::new("tar")
        .arg(mode)
        .arg(output)
        .arg("-C")
        .arg(folder)
        .args(members)
        .status()
        .context("run tar")?;
    ensure!(status.success(), "cannot create {}", output.display());
    Ok(())
}

fn deployment_contract(compose: &str, routers: &str, manifest: &str, version: &str) -> Result<()> {
    let manifest: Value = serde_yaml::from_str(manifest)?;
    ensure!(
        manifest.get("oauth2").is_some(),
        "manifest must declare the VOS OAuth2 bridge"
    );
    ensure!(
        compose.contains("HeaderRegexp(`Sec-Fetch-Dest`, `document`)")
            && compose.contains(HASH_ROUTE),
        "Compose must redirect top-level documents to the VOS application route"
    );
    let mut compose: Value = serde_yaml::from_str(compose)?;
    compose.apply_merge()?;
    ensure!(
        compose["networks"]["vos_default"]["external"].as_bool() == Some(true),
        "vos_default must be external"
    );
    let services = compose["services"]
        .as_mapping()
        .context("missing Compose services")?;
    ensure!(
        services
            .values()
            .all(|service| service["networks"]["vos_default"]["aliases"]
                .as_sequence()
                .is_some_and(|aliases| !aliases.is_empty())),
        "each service must declare VOS network aliases"
    );

    let router: Value = serde_yaml::from_str(routers)?;
    ensure!(
        router["router-type"] == "structured",
        "expected structured VOS router"
    );
    let entries = router["routers"]
        .as_sequence()
        .context("missing VOS routes")?;
    let mut seen = BTreeSet::new();
    for entry in entries {
        ensure!(
            entry["kind"] == "page" && entry["embed"].as_bool() == Some(true),
            "expected an embedded root-level page"
        );
        let src = entry["iframe-src"].as_str().context("missing iframe-src")?;
        let prefix = format!("{ENTRY}?v={version}&page=");
        let page = src
            .strip_prefix(&prefix)
            .context("unexpected VOS iframe path")?;
        ensure!(
            PAGES.contains(&page) && seen.insert(page),
            "unexpected or duplicate VOS page {page}"
        );
        if page == "overview" {
            ensure!(
                entry["id"] == "v-scheduler" && entry["entry-point"].as_bool() == Some(true),
                "overview must declare the V-Scheduler entry page"
            );
        }
    }
    ensure!(seen.len() == PAGES.len(), "the package omits VOS pages");
    Ok(())
}

fn verify(inner: &Path, outer: &Path, version: &str) -> Result<()> {
    let listing = tar_output(&["tzf"], inner, None)?;
    let listing: BTreeSet<_> = listing.lines().collect();
    ensure!(
        FILES.iter().all(|member| listing.contains(member)),
        "the pull package omits required root files"
    );
    ensure!(
        tar_output(&["tf"], outer, None)?.lines().eq(["app.tar.gz"]),
        "the outer package must contain exactly app.tar.gz"
    );
    let placeholder = regex::Regex::new(r"__[A-Z0-9_]+__")?;
    for file in listing
        .iter()
        .copied()
        .filter(|file| !file.ends_with('/') && *file != "icon.png")
    {
        let text = tar_output(&["xOf"], inner, Some(file))?;
        for value in placeholder.find_iter(&text) {
            ensure!(
                matches!(
                    value.as_str(),
                    "__VOS_APP_CONTEXT__" | "__VOS_ACCESS_TOKEN__"
                ),
                "unrendered placeholder in {file}"
            );
        }
    }
    template::verify_manifest(inner, FRONTEND)?;
    template::verify_service_images(inner)?;
    deployment_contract(
        &tar_output(&["xOf"], inner, Some("docker-compose.yml"))?,
        &tar_output(&["xOf"], inner, Some("routers.yml"))?,
        &tar_output(&["xOf"], inner, Some("manifest.yml"))?,
        version,
    )
}

fn stage(
    source: &Path,
    stage: &Path,
    version: &str,
    render_images: impl FnOnce(&Path) -> Result<()>,
    dependencies: impl FnOnce(&Path) -> Result<()>,
) -> Result<()> {
    fs::create_dir(stage)?;
    let env_file = stage.join(".env");
    render_images(&env_file)?;
    for file in FILES
        .into_iter()
        .filter(|file| !matches!(*file, ".env" | "icon.png"))
    {
        let images = (file == "docker-compose.yml").then_some(env_file.as_path());
        template::render(&source.join(file), &stage.join(file), version, images)?;
    }
    dependencies(&stage.join("manifest.yml"))?;
    fs::copy(source.join("icon.png"), stage.join("icon.png"))?;
    for project in PROJECTS {
        let project = Path::new("projects").join(project);
        fs::create_dir_all(stage.join(&project))?;
        let file = project.join("docker-compose.yml");
        template::render(&source.join(&file), &stage.join(file), version, None)?;
    }
    Ok(())
}

fn assemble(
    source: &Path,
    dist: &Path,
    version: &str,
    images: impl FnOnce(&Path) -> Result<()>,
    dependencies: impl FnOnce(&Path) -> Result<()>,
) -> Result<()> {
    fs::create_dir_all(dist)?;
    let work = tempfile::Builder::new()
        .prefix(".package-")
        .tempdir_in(dist)?;
    let staging = work.path().join("staging");
    stage(source, &staging, version, images, dependencies)?;
    let inner = work.path().join("app.tar.gz");
    let outer = work.path().join("pull.tar");
    let mut members = FILES.to_vec();
    members.push("projects");
    archive(&staging, &inner, "czf", &members)?;
    archive(work.path(), &outer, "cf", &["app.tar.gz"])?;
    verify(&inner, &outer, version)?;
    let destination = dist.join(format!("v_scheduler_{version}_pull.tar"));
    fs::rename(outer, &destination)?;
    println!("VOS sidebar route: {HASH_ROUTE}");
    println!("Done: {}", destination.display());
    Ok(())
}

pub(super) fn run(app: &Path, args: &[OsString]) -> Result<()> {
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--image-source") => ensure!(
                args.next().is_some_and(|mode| mode == "pull"),
                "only pull mode is supported"
            ),
            Some("--platform" | "--profile") => {
                bail!("VOS selects the profile at installation; the package includes every profile")
            }
            Some("--help" | "-h") => {
                println!("Usage: ./scripts/package.sh [--image-source pull]");
                return Ok(());
            }
            _ => bail!("unknown packaging argument {arg:?}"),
        }
    }
    let version = match env::var("PACKAGE_VERSION")
        .ok()
        .filter(|value| !value.is_empty())
    {
        Some(version) => version,
        None => fs::read_to_string(app.join("VERSION"))?
            .split_whitespace()
            .collect(),
    };
    ensure!(is_version(&version), "invalid package version");
    let home = env::var_os("HOME").context("HOME is required to locate Feishu settings")?;
    let home = Path::new(&home);
    let preferred = env::var_os("FEISHU_CONFIG_FILE")
        .filter(|path| !path.is_empty())
        .map_or_else(|| home.join(".feishu.components.json"), Into::into);
    let fallback = env::var_os("FEISHU_FALLBACK_CONFIG_FILE")
        .filter(|path| !path.is_empty())
        .map_or_else(|| home.join(".feishu.json"), Into::into);
    assemble(
        &app.join("src"),
        &app.join("dist"),
        &version,
        |path| feishu::write_images(path, [&preferred, &fallback]),
        |path| resolve_dependencies(path, &app.join("dependency-releases.json"), GITHUB_API),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_and_reopens_both_archive_layers() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let temp = tempfile::tempdir().unwrap();
        let dist = temp.path();
        assemble(&root.join("src"), dist, "0.0.999", |file| {
            fs::write(file, "V_SCHEDULER_AMD_IMAGE=registry.example/scheduler:a\nV_SCHEDULER_ARM_IMAGE=registry.example/scheduler:b\nOLLAMA_SERVER_AMD_IMAGE=registry.example/ollama:a\nOLLAMA_SERVER_ARM_IMAGE=registry.example/ollama:b\nOLLAMA_SERVER_ARM_WITHOUT_CUDA_IMAGE=registry.example/ollama:c\nOLLAMA_SERVER_L4T_IMAGE=registry.example/ollama:d\nOLLAMA_SERVER_THOR_SPARK_IMAGE=registry.example/ollama:e\n")?;
            Ok(())
        }, |_| Ok(())).unwrap();
        assert!(dist.join("v_scheduler_0.0.999_pull.tar").is_file());
        assert_eq!(dist.read_dir().unwrap().count(), 1);
    }
}
