mod api_documentation;
mod appstore;
mod feishu;
mod github_release;
mod image;
mod package;
mod rust_builder;
mod template;
mod version;

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_yaml::Mapping;
use std::{collections::BTreeMap, env, fs, path::Path, time::Duration};

const GITHUB_API: &str = "https://api.github.com";

#[derive(Deserialize)]
struct CatalogApp {
    id: String,
    latest_version: Option<String>,
}

#[derive(Deserialize)]
struct Catalog {
    code: i64,
    data: Vec<CatalogApp>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
}

#[derive(Deserialize)]
struct Release {
    #[serde(default)]
    id: String,
    #[serde(default)]
    repository: String,
    #[serde(default)]
    channel: String,
    #[serde(default)]
    version: String,
    tag_name: String,
    published_at: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<Asset>,
}

fn is_version(value: &str) -> bool {
    let parts: Vec<_> = value.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
}

fn published_release(id: &str, release: Release) -> Result<String> {
    let version = release
        .tag_name
        .strip_prefix('v')
        .unwrap_or(&release.tag_name);
    ensure!(
        is_version(version)
            && !release.draft
            && !release.prerelease
            && release
                .published_at
                .as_deref()
                .is_some_and(|date| !date.is_empty()),
        "{id}: no supported published Release version"
    );
    ensure!(
        release
            .assets
            .iter()
            .any(|asset| asset.name.ends_with("_pull.tar")),
        "{id}: published Release has no VOS pull package"
    );
    Ok(version.to_owned())
}

fn apply_requirements(
    dependencies: &mut [serde_yaml::Value],
    repositories: &BTreeMap<String, String>,
    mut lookup: impl FnMut(&str, &str) -> Result<String>,
) -> Result<Vec<(String, String)>> {
    let mut resolved = Vec::with_capacity(dependencies.len());
    for dependency in dependencies.iter() {
        let id = dependency["id"]
            .as_str()
            .context("dependency is missing its app ID")?;
        let repo = repositories
            .get(id)
            .filter(|repo| !repo.is_empty())
            .with_context(|| format!("{id}: dependency release repository is not configured"))?;
        resolved.push((id.to_owned(), lookup(id, repo)?));
    }
    for (dependency, (_, version)) in dependencies.iter_mut().zip(&resolved) {
        dependency["version"] = serde_yaml::Value::String(format!(">={version}"));
    }
    Ok(resolved)
}

fn resolve_dependencies(manifest_path: &Path, repository_path: &Path, api: &str) -> Result<()> {
    let mut manifest: Mapping = serde_yaml::from_slice(&fs::read(manifest_path)?)?;
    let Some(dependencies) = manifest
        .get_mut("dependencies")
        .and_then(|d| d.get_mut("apps"))
    else {
        return Ok(());
    };
    let dependencies = dependencies
        .as_sequence_mut()
        .context("dependencies.apps must be a list")?;
    if dependencies.is_empty() {
        return Ok(());
    }
    let repositories = serde_json::from_slice(&fs::read(repository_path)?)?;
    let client = reqwest::blocking::Client::builder()
        .user_agent("V-Scheduler VOS package")
        .timeout(Duration::from_secs(30))
        .build()?;
    let catalog = env::var("VOS_DEPENDENCY_CATALOG_URL")
        .ok()
        .filter(|value| !value.is_empty())
        .map(|base| -> Result<_> {
            let url = format!("{}/api/appstore/apps", base.trim_end_matches('/'));
            let catalog: Catalog = client.get(url).send()?.error_for_status()?.json()?;
            ensure!(
                catalog.code == 0,
                "App Store dependency catalog is unavailable"
            );
            Ok(catalog
                .data
                .into_iter()
                .map(|app| (app.id, app.latest_version))
                .collect::<BTreeMap<_, _>>())
        })
        .transpose()?;
    let token = env::var("VOS_DEPENDENCY_RELEASE_TOKEN")
        .ok()
        .filter(|value| !value.is_empty())
        .or_else(|| env::var("GH_TOKEN").ok())
        .filter(|value| !value.is_empty());
    let versions = apply_requirements(dependencies, &repositories, |id, repo| {
        if let Some(catalog) = &catalog {
            let version = catalog
                .get(id)
                .and_then(Option::as_deref)
                .filter(|version| is_version(version))
                .with_context(|| format!("{id}: no published App Store version"))?;
            return Ok(version.to_owned());
        }
        if api == GITHUB_API {
            let url = format!("https://raw.githubusercontent.com/ictrektech/vos-publisher/catalog/versions/{id}.json");
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?;
            let response = client
                .get(url)
                .query(&[("at", now.as_millis() as u64)])
                .timeout(Duration::from_secs(12))
                .send();
            let response = match response {
                Ok(r) if !r.status().is_server_error() => r,
                _ => client
                    .get(format!("https://api.github.com/repos/ictrektech/vos-publisher/contents/versions/{id}.json?ref=catalog"))
                    .header("Accept", "application/vnd.github.raw+json")
                    .send()?,
            };
            let release: Release = response.error_for_status()?.json()?;
            ensure!(
                release.id == id
                    && release.repository == repo
                    && release.channel == "stable"
                    && release.tag_name == format!("v{}", release.version),
                "Invalid stable catalog record"
            );
            return published_release(id, release);
        }
        let mut request = client
            .get(format!(
                "{}/repos/{repo}/releases/latest",
                api.trim_end_matches('/')
            ))
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28");
        if let Some(token) = &token {
            request = request.bearer_auth(token);
        }
        published_release(id, request.send()?.error_for_status()?.json()?)
    })?;
    fs::write(manifest_path, serde_yaml::to_string(&manifest)?)?;
    for (id, version) in versions {
        println!("Dependency resolved: {id} published={version} package=>={version}");
    }
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    match args.as_slice() {
        [action, path, app_id, version] if action == "verify-asset" => {
            let actual = appstore::package_version(
                Path::new(path),
                app_id.to_str().context("invalid app ID")?,
                version.to_str().context("invalid version")?,
            )?;
            println!("Verified package {actual}");
            Ok(())
        }
        [action, path, app_id, version] if action == "publish-asset" => appstore::publish_asset(
            Path::new(path),
            app_id.to_str().context("invalid app ID")?,
            version.to_str().context("invalid version")?,
        ),
        [action, root, options @ ..]
            if action == "publish-image" || action == "publish-gateway-image" =>
        {
            image::publish(Path::new(root), options, action == "publish-gateway-image")
        }
        [action, root] if action == "publish-rust-builder" => {
            rust_builder::publish(Path::new(root))
        }
        [action, root, options @ ..] if action == "package" => {
            package::run(Path::new(root), options)
        }
        [action] if action == "write-release-credentials" => {
            github_release::write_feishu_credentials()
        }
        [action, repo, tag] if action == "github-release" || action == "github-store-package" => {
            let tag = tag.to_str().context("invalid release tag")?;
            let repo = Path::new(repo);
            if action == "github-release" {
                github_release::publish(repo, tag)
            } else {
                github_release::publish_store_package(repo, tag)
            }
        }
        [action, app, version] if action == "appstore-package" || action == "appstore-publish" => {
            let version = version.to_str().context("invalid release version")?;
            let app = Path::new(app);
            if action == "appstore-package" {
                appstore::build_package(app, version)
            } else {
                appstore::publish(app, version)
            }
        }
        [action, app, part @ ..] if action == "bump-version" => {
            let part = match part {
                [] => "patch",
                [part] => part.to_str().context(version::USAGE)?,
                _ => bail!("{}", version::USAGE),
            };
            version::publish(Path::new(app), part)
        }
        [action, root] if action == "verify-api-documentation" => {
            api_documentation::verify(Path::new(root))
        }
        [action, output, preferred, fallback] if action == "resolve-images" => {
            feishu::write_images(
                Path::new(output),
                [Path::new(preferred), Path::new(fallback)],
            )
        }
        [action, src, dst, version, variables @ ..] if action == "render" => {
            let version = version.to_str().context("invalid app version")?;
            let variables = match variables {
                [] => None,
                [path] => Some(Path::new(path)),
                _ => bail!(
                    "usage: vos-package-tools render SOURCE DESTINATION VERSION [COMPOSE_ENV]"
                ),
            };
            template::render(Path::new(src), Path::new(dst), version, variables)
        }
        [action, archive] if action == "verify-images" => {
            template::verify_service_images(Path::new(archive))
        }
        [action, archive, frontend] if action == "verify-manifest" => template::verify_manifest(
            Path::new(archive),
            frontend.to_str().context("invalid frontend path")?,
        ),
        [manifest, flag, repositories] if flag == "--repositories" => {
            resolve_dependencies(Path::new(manifest), Path::new(repositories), GITHUB_API)
        }
        [manifest, repo_flag, repositories, api_flag, endpoint]
            if repo_flag == "--repositories" && api_flag == "--api-url" =>
        {
            resolve_dependencies(
                Path::new(manifest),
                Path::new(repositories),
                endpoint.to_str().context("invalid API URL")?,
            )
        }
        _ => bail!("usage: vos-package-tools MANIFEST --repositories FILE [--api-url URL]"),
    }
}
