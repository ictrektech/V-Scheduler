use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    path::Path,
    process::{Command, Output},
    thread,
    time::Duration,
};

const MANIFEST: &str = "dependencies:\n  apps:\n  - id: com.ictrek.pgv\n    version: '>=0.0.99'\n";
const REPOSITORIES: &str = r#"{"com.ictrek.pgv":"ictrektech/pgv"}"#;

fn request(package: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_vos-dependency-resolver"));
    command
        .arg(package.join("manifest.yml"))
        .arg("--repositories")
        .arg(package.join("repositories.json"))
        .env_remove("VOS_DEPENDENCY_CATALOG_URL")
        .env_remove("VOS_DEPENDENCY_RELEASE_TOKEN")
        .env_remove("GH_TOKEN")
        .env("NO_PROXY", "127.0.0.1");
    command
}

fn resolve(payload: Value, catalog: bool) -> (Output, String) {
    let package = tempfile::tempdir().unwrap();
    let manifest = package.path().join("manifest.yml");
    fs::write(&manifest, MANIFEST).unwrap();
    fs::write(package.path().join("repositories.json"), REPOSITORIES).unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let mut request = BufReader::new(&mut stream);
        let mut first = String::new();
        request.read_line(&mut first).unwrap();
        let expected_path = if catalog {
            "/api/appstore/apps"
        } else {
            "/repos/ictrektech/pgv/releases/latest"
        };
        assert!(
            first.starts_with(&format!("GET {expected_path} ")),
            "{first}"
        );
        for line in request.lines() {
            if line.unwrap().is_empty() {
                break;
            }
        }
        let body = payload.to_string();
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        ).unwrap();
    });
    let mut command = request(package.path());
    if catalog {
        command.env("VOS_DEPENDENCY_CATALOG_URL", base);
    } else {
        command.args(["--api-url", &base]);
    }
    let output = command.output().unwrap();
    if output.status.success() {
        server.join().unwrap();
    }
    (output, fs::read_to_string(manifest).unwrap())
}

fn release(tag_name: &str) -> Value {
    json!({
        "tag_name": tag_name,
        "published_at": "2026-10-15T00:00:00Z",
        "draft": false,
        "prerelease": false,
        "assets": [{"name": "pgv_pull.tar"}]
    })
}

#[test]
fn reads_app_store_version_without_github_credentials() {
    let (result, manifest) = resolve(
        json!({
            "code": 0, "data": [{"id": "com.ictrek.pgv", "latest_version": "0.0.47"}]
        }),
        true,
    );
    assert!(result.status.success(), "{:?}", result);
    assert!(manifest.contains(">=0.0.47"));
}

#[test]
fn fails_when_app_store_has_no_release() {
    let (result, manifest) = resolve(json!({"code": 0, "data": []}), true);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("no published App Store version"));
    assert_eq!(manifest, MANIFEST);
}

#[test]
fn replaces_stale_versions_with_the_current_github_release() {
    for version in ["0.0.14", "0.0.16"] {
        let (result, manifest) = resolve(release(&format!("v{version}")), false);
        assert!(result.status.success(), "{:?}", result);
        assert!(manifest.contains(&format!(">={version}")));
    }
}

#[test]
fn rejects_drafts_prereleases_missing_tags_and_missing_packages() {
    let mut draft = release("v0.0.15");
    draft["draft"] = json!(true);
    let mut prerelease = release("v0.0.15");
    prerelease["prerelease"] = json!(true);
    let mut missing_assets = release("v0.0.15");
    missing_assets["assets"] = json!([]);
    let mut unpublished = release("v0.0.15");
    unpublished["published_at"] = Value::Null;
    for payload in [draft, prerelease, missing_assets, unpublished, release("")] {
        let (result, manifest) = resolve(payload, false);
        assert!(!result.status.success());
        assert_eq!(manifest, MANIFEST);
    }
}

#[test]
fn missing_dependency_map_or_unreachable_catalog_does_not_modify_manifest() {
    let package = tempfile::tempdir().unwrap();
    let manifest = package.path().join("manifest.yml");
    fs::write(&manifest, MANIFEST).unwrap();
    fs::write(package.path().join("repositories.json"), "{}").unwrap();
    assert!(!request(package.path()).output().unwrap().status.success());
    assert_eq!(fs::read_to_string(&manifest).unwrap(), MANIFEST);

    fs::write(package.path().join("repositories.json"), REPOSITORIES).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    let result = request(package.path())
        .env("VOS_DEPENDENCY_CATALOG_URL", base)
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert_eq!(fs::read_to_string(&manifest).unwrap(), MANIFEST);
}

#[test]
fn manifest_without_dependencies_needs_no_network() {
    let package = tempfile::tempdir().unwrap();
    fs::write(
        package.path().join("manifest.yml"),
        "id: com.ictrek.v-scheduler\n",
    )
    .unwrap();
    let result = request(package.path())
        .env("VOS_DEPENDENCY_CATALOG_URL", "invalid")
        .output()
        .unwrap();
    assert!(result.status.success());
}
