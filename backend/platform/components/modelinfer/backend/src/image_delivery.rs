use std::{
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use base64::{Engine, engine::general_purpose::STANDARD};
use crate::{
    error::{ModelinferError, codes},
    ssh::{RealSshExec, SshExec, SshTarget},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const PULL_TIMEOUT: Duration = Duration::from_secs(150);
const RELAY_TIMEOUT: Duration = Duration::from_secs(1800);

fn failure() -> ModelinferError {
    ModelinferError::new(codes::SSH_COMMAND_FAILED, "backend_image_pull_failed")
}

fn target_arch(arch: &str) -> Option<&'static str> {
    match arch {
        "aarch64" | "arm64" => Some("arm64"),
        "x86_64" | "amd64" => Some("amd64"),
        _ => None,
    }
}

fn registry_auth(document: &Value, repository: &str) -> Option<Vec<u8>> {
    let registry = repository.split_once('/')?.0;
    let credentials = document["auths"].as_object()?;
    let (_, entry) = credentials
        .iter()
        .filter(|(key, entry)| {
            let key = key.trim_start_matches("https://").trim_end_matches('/');
            (key == repository
                || repository
                    .strip_prefix(key)
                    .is_some_and(|rest| rest.starts_with('/')))
                && entry["auth"].as_str().is_some_and(|auth| !auth.is_empty())
        })
        .max_by_key(|(key, _)| key.len())?;
    serde_json::to_vec(&json!({"auths":{(registry):{"auth":entry["auth"]}}})).ok()
}

fn image_hub_directory() -> PathBuf {
    PathBuf::from("/var/lib/image-hub")
}

fn read_json(path: &Path) -> Option<Value> {
    let info = std::fs::symlink_metadata(path).ok()?;
    if !info.is_file() || info.len() > 256 * 1024 {
        return None;
    }
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

fn configured_registry_auth(settings: &Value, repository: &str) -> Option<Vec<u8>> {
    let registry = repository.split_once('/')?.0;
    let credential = settings["registries"].as_array()?.iter().find(|entry| {
        entry["host"].as_str().is_some_and(|host| {
            host.trim()
                .trim_end_matches('/')
                .eq_ignore_ascii_case(registry)
        })
    })?;
    let username = credential["username"]
        .as_str()
        .filter(|value| !value.is_empty())?;
    let password = credential["password"]
        .as_str()
        .filter(|value| !value.is_empty())?;
    let auth = STANDARD.encode(format!("{username}:{password}"));
    serde_json::to_vec(&json!({"auths":{(registry):{"auth":auth}}})).ok()
}

pub enum DeliveryProgress {
    Pulling,
    Staging(PathBuf),
    Sending { bytes: Arc<AtomicU64>, total: u64 },
}

struct CountingReader {
    file: std::fs::File,
    bytes: Arc<AtomicU64>,
}

impl Read for CountingReader {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let count = self.file.read(buffer)?;
        self.bytes.fetch_add(count as u64, Ordering::Relaxed);
        Ok(count)
    }
}

pub async fn prepare(
    ssh: &RealSshExec,
    target: &SshTarget,
    image: &str,
    repository: &str,
    hardware_arch: &str,
    report: impl Fn(DeliveryProgress),
) -> Result<(), ModelinferError> {
    prepare_image(ssh, target, image, repository, hardware_arch, None, report).await
}

pub async fn prepare_resumable(
    ssh: &RealSshExec,
    target: &SshTarget,
    image: &str,
    repository: &str,
    hardware_arch: &str,
    node_id: &str,
    report: impl Fn(DeliveryProgress),
) -> Result<(), ModelinferError> {
    prepare_image(
        ssh,
        target,
        image,
        repository,
        hardware_arch,
        Some(node_id),
        report,
    )
    .await
}

async fn prepare_image(
    ssh: &RealSshExec,
    target: &SshTarget,
    image: &str,
    repository: &str,
    hardware_arch: &str,
    resume_node: Option<&str>,
    report: impl Fn(DeliveryProgress),
) -> Result<(), ModelinferError> {
    let arch = if let Some(arch) = target_arch(hardware_arch) {
        arch
    } else {
        let actual = ssh.run(target, "uname -m").await?;
        target_arch(actual.stdout.trim()).ok_or_else(failure)?
    };
    // image 有上游校验的 registry/repository/tag 字符集，arch 来自固定映射。
    let inspect = format!(
        "test \"$(docker image inspect --format '{{{{.Os}}}}/{{{{.Architecture}}}}' '{image}' 2>/dev/null)\" = 'linux/{arch}'"
    );
    if ssh.run(target, &inspect).await?.success() {
        return Ok(());
    }
    report(DeliveryProgress::Pulling);
    let hub = image_hub_directory();
    let credentials = read_json(&hub.join("settings.json"))
        .and_then(|doc| configured_registry_auth(&doc, repository))
        .or_else(|| {
            read_json(&hub.join("auth.json")).and_then(|doc| registry_auth(&doc, repository))
        });
    if let Some(credentials) = &credentials {
        let pull = format!(
            "umask 077; cfg=$(mktemp -d) || exit 1; trap 'rm -rf \"$cfg\"' EXIT; \
             cat >\"$cfg/config.json\" && timeout 140s docker --config \"$cfg\" pull --platform 'linux/{arch}' '{image}' >/dev/null && {inspect}"
        );
        if ssh
            .run_with_docker_input(
                target,
                &pull,
                std::io::Cursor::new(credentials.clone()),
                PULL_TIMEOUT,
            )
            .await
            .is_ok_and(|result| result.success())
        {
            return Ok(());
        }
    }
    let pull = format!(
        "timeout 140s docker pull --platform 'linux/{arch}' '{image}' >/dev/null && {inspect}"
    );
    if ssh
        .run_with_timeout(target, &pull, PULL_TIMEOUT)
        .await
        .is_ok_and(|result| result.success())
    {
        return Ok(());
    }

    // docker-archive 以 tag 恢复引用。摘要引用仍由节点直接拉取。
    if image.contains('@') {
        return Err(failure());
    }
    let staging = tempfile::Builder::new()
        .prefix("backend-relay-")
        .tempdir_in(&hub)
        .map_err(|_| failure())?;
    let relay_auth = credentials
        .map(|credentials| {
            let mut authfile = tempfile::NamedTempFile::new_in(staging.path())?;
            authfile.write_all(&credentials)?;
            Ok::<_, std::io::Error>(authfile)
        })
        .transpose()
        .map_err(|_| failure())?;
    let auth_path = relay_auth.as_ref().map(|auth| auth.path());
    let archive = staging.path().join("image.tar");
    if let Some(node_id) = resume_node {
        return relay_resumable(
            ssh, target, image, repository, arch, node_id, &inspect, auth_path, &report,
        )
        .await;
    }
    copy_relay(image, image, arch, auth_path, &archive, &report).await?;
    load_archive(ssh, target, &archive, &inspect, &report).await
}

async fn load_archive(
    ssh: &dyn SshExec, target: &SshTarget, archive: &Path, inspect: &str,
    report: &impl Fn(DeliveryProgress),
) -> Result<(), ModelinferError> {
    let file = std::fs::File::open(archive).map_err(|_| failure())?;
    let total = file.metadata().map_err(|_| failure())?.len();
    let bytes = Arc::new(AtomicU64::new(0));
    report(DeliveryProgress::Sending { bytes: bytes.clone(), total });
    let input = CountingReader { file, bytes };
    let load = format!("docker image load >/dev/null && {inspect}");
    let output = ssh.stream_docker_input(target, &load, Box::new(input), RELAY_TIMEOUT).await?;
    if output.success() { Ok(()) } else { Err(failure()) }
}

/// Export the required architecture from the controller's cached registry and
/// stream it over the existing node channel. No inbound registry port, target
/// skopeo/socat installation, Docker daemon reconfiguration or host IP is needed.
pub async fn deliver_cached(
    ssh: &dyn SshExec, target: &SshTarget, image: &str, registry_base: &str,
) -> Result<(), ModelinferError> {
    let (repository, tag) = crate::images::normalize_image_ref(image)?;
    let image = format!("{repository}:{tag}");
    let result = ssh.run(target, "uname -m").await?;
    if !result.success() { return Err(failure()); }
    let arch = target_arch(result.stdout.trim()).ok_or_else(failure)?;
    let registry = reqwest::Url::parse(registry_base).map_err(|_| failure())?;
    if !matches!(registry.scheme(), "http" | "https") || registry.host_str().is_none()
        || !registry.username().is_empty() || registry.password().is_some()
        || registry.query().is_some() || registry.fragment().is_some() {
        return Err(failure());
    }
    let source = format!("{}/{image}", registry_base.trim_start_matches("https://").trim_start_matches("http://").trim_end_matches('/'));
    let staging = tempfile::Builder::new().prefix("cached-image-relay-")
        .tempdir_in(image_hub_directory()).map_err(|_| failure())?;
    let archive = staging.path().join("image.tar");
    copy_relay_transport(&source, &image, arch, None, &archive, &|_| {}, registry.scheme()=="http").await?;
    let inspect = format!("test \"$(docker image inspect --format '{{{{.Os}}}}/{{{{.Architecture}}}}' '{image}' 2>/dev/null)\" = 'linux/{arch}'");
    load_archive(ssh, target, &archive, &inspect, &|_| {}).await
}

async fn copy_relay(
    source: &str,
    image: &str,
    arch: &str,
    authfile: Option<&Path>,
    archive: &Path,
    report: &impl Fn(DeliveryProgress),
) -> Result<(), ModelinferError> {
    copy_relay_transport(source, image, arch, authfile, archive, report, false).await
}

async fn copy_relay_transport(
    source: &str, image: &str, arch: &str, authfile: Option<&Path>, archive: &Path,
    report: &impl Fn(DeliveryProgress), insecure: bool,
) -> Result<(), ModelinferError> {
    report(DeliveryProgress::Staging(archive.to_owned()));
    let mut copy = tokio::process::Command::new("skopeo");
    copy.args(["--override-os", "linux", "--override-arch", arch, "copy"]);
    if insecure { copy.arg("--src-tls-verify=false"); }
    if let Some(authfile) = authfile {
        copy.arg("--src-authfile").arg(authfile);
    }
    copy.arg(format!("docker://{source}"))
        .arg(format!("docker-archive:{}:{image}", archive.display()))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    match tokio::time::timeout(RELAY_TIMEOUT, copy.status()).await {
        Ok(Ok(status)) if status.success() => Ok(()),
        _ => Err(failure()),
    }
}

async fn relay_resumable(
    ssh: &RealSshExec,
    target: &SshTarget,
    image: &str,
    repository: &str,
    arch: &str,
    node_id: &str,
    inspect: &str,
    authfile: Option<&Path>,
    report: &impl Fn(DeliveryProgress),
) -> Result<(), ModelinferError> {
    let mut resolve = tokio::process::Command::new("skopeo");
    resolve.args([
        "--override-os",
        "linux",
        "--override-arch",
        arch,
        "inspect",
        "--no-tags",
        "--format",
        "{{.Digest}}",
    ]);
    if let Some(authfile) = authfile {
        resolve.arg("--authfile").arg(authfile);
    }
    resolve.arg(format!("docker://{image}")).kill_on_drop(true);
    let response = tokio::time::timeout(Duration::from_secs(40), resolve.output())
        .await
        .map_err(|_| failure())?
        .map_err(|_| failure())?;
    let digest = std::str::from_utf8(&response.stdout)
        .map_err(|_| failure())?
        .trim();
    if !response.status.success() || !digest.strip_prefix("sha256:").is_some_and(valid_sha256) {
        return Err(failure());
    }

    let cache = image_hub_directory().join("inference-image-relay");
    std::fs::create_dir_all(&cache).map_err(|_| failure())?;
    clear_old_relay_files(&cache);
    let key = hex::encode(Sha256::digest(
        format!("{node_id}|{image}|{arch}|{digest}").as_bytes(),
    ));
    let archive = cache.join(format!("{key}.tar"));
    if !archive.is_file() {
        let staging = tempfile::Builder::new()
            .prefix("pending-")
            .tempdir_in(&cache)
            .map_err(|_| failure())?;
        let partial = staging.path().join("image.tar");
        copy_relay(
            &format!("{repository}@{digest}"),
            image,
            arch,
            authfile,
            &partial,
            report,
        )
        .await?;
        std::fs::rename(partial, &archive).map_err(|_| failure())?;
    }
    let checksum = tokio::process::Command::new("sha256sum")
        .arg(&archive)
        .output()
        .await
        .map_err(|_| failure())?;
    if !checksum.status.success() {
        return Err(failure());
    }
    let checksum = std::str::from_utf8(&checksum.stdout)
        .map_err(|_| failure())?
        .split_whitespace()
        .next()
        .filter(|value| valid_sha256(value))
        .ok_or_else(failure)?;
    let mut file = std::fs::File::open(&archive).map_err(|_| failure())?;
    let total = file.metadata().map_err(|_| failure())?.len();
    let directory =
        r#"umask 077; dir="$HOME/.cache/v-scheduler/inference-images"; mkdir -p "$dir" || exit 1"#;
    let prepare =
        format!(r#"{directory}; file="$dir/{checksum}.tar"; test ! -L "$file" || exit 1"#);
    let get_offset =
        format!(r#"{prepare}; if test -f "$file"; then wc -c <"$file"; else echo 0; fi"#);
    let answer = ssh.run(target, &get_offset).await?;
    let offset: u64 = answer
        .stdout
        .trim()
        .parse()
        .ok()
        .filter(|size| *size <= total && answer.success())
        .ok_or_else(failure)?;
    file.seek(SeekFrom::Start(offset)).map_err(|_| failure())?;
    let bytes = Arc::new(AtomicU64::new(offset));
    report(DeliveryProgress::Sending {
        bytes: bytes.clone(),
        total,
    });
    let input = CountingReader { file, bytes };
    let load = format!(
        r#"{prepare}
         test ! -L "$file.lock" || exit 1
         exec 9>"$file.lock"; flock -n 9 || exit 1
         touch "$file" || exit 1
         test "$(wc -c <"$file")" -eq {offset} || exit 1
         cat >>"$file" || exit 1
         test "$(wc -c <"$file")" -eq {total} || exit 1
         if ! printf '%s  %s\n' '{checksum}' "$file" | sha256sum --check --status; then rm -f "$file"; exit 1; fi
         docker image load -i "$file" >/dev/null && {inspect} && rm -f "$file""#
    );
    if !ssh
        .run_with_docker_input(target, &load, input, RELAY_TIMEOUT)
        .await?
        .success()
    {
        return Err(failure());
    }
    let _ = std::fs::remove_file(archive);
    Ok(())
}

fn valid_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn clear_old_relay_files(cache: &Path) {
    let Ok(files) = std::fs::read_dir(cache) else {
        return;
    };
    for entry in files.flatten() {
        if entry
            .path()
            .file_stem()
            .and_then(|id| id.to_str())
            .is_some_and(valid_sha256)
            && entry.path().extension().is_some_and(|ext| ext == "tar")
            && entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|age| age.elapsed().ok())
                .is_some_and(|age| age > Duration::from_secs(86400))
        {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_platform_comes_from_target_hardware() {
        assert_eq!(target_arch("aarch64"), Some("arm64"));
        assert_eq!(target_arch("x86_64"), Some("amd64"));
        assert_eq!(target_arch("unknown"), None);
    }

    #[test]
    fn sends_only_matching_registry_credentials_and_prefers_repository_scope() {
        let doc = json!({"auths":{
            "registry.example": {"auth": "registry"},
            "registry.example/group": {"auth": "scoped"},
            "registry.example/group-other": {"auth": "other-group"},
            "other.example": {"auth": "other-registry"}
        }});
        let auth = registry_auth(&doc, "registry.example/group/voice").unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&auth).unwrap(),
            json!({"auths":{"registry.example":{"auth":"scoped"}}})
        );
        assert!(registry_auth(&doc, "unconfigured.example/group/voice").is_none());
    }

    #[test]
    fn uses_image_hub_settings_without_a_prior_pull() {
        let settings = json!({"registries": [
            {"host": "unrelated.example", "username": "foreign", "password": "other"},
            {"host": "REGISTRY.example:5000", "username": "reader", "password": "test:pass"},
            {"host": "empty.example", "username": "reader", "password": ""}
        ]});
        let credentials =
            configured_registry_auth(&settings, "registry.example:5000/group/voice").unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&credentials).unwrap(),
            json!({"auths":{"registry.example:5000":{"auth": STANDARD.encode("reader:test:pass")}}})
        );
        assert!(configured_registry_auth(&settings, "empty.example/group/voice").is_none());
        assert!(configured_registry_auth(&settings, "registry.example/group/voice").is_none());
    }
}

#[cfg(test)]
mod relay_tests {
    use super::*;
    use crate::ssh::SshOutput;
    use std::sync::Mutex;

    struct Receiver { received: Mutex<Vec<u8>>, exit_code: i32 }
    #[async_trait::async_trait]
    impl SshExec for Receiver {
        async fn run(&self, _: &SshTarget, _: &str) -> Result<SshOutput, ModelinferError> {
            unreachable!("archive delivery must use the streaming node channel")
        }
        async fn upload(&self, _: &SshTarget, _: &Path, _: &str) -> Result<(), ModelinferError> {
            unreachable!("archive delivery must not upload an installation script")
        }
        async fn stream_docker_input(&self, _: &SshTarget, cmd: &str, mut input: Box<dyn Read + Send>, _: Duration) -> Result<SshOutput, ModelinferError> {
            assert_eq!(cmd, "docker image load >/dev/null && verify-image");
            input.read_to_end(&mut self.received.lock().unwrap()).unwrap();
            Ok(SshOutput { exit_code: self.exit_code, stdout: String::new(), stderr: String::new() })
        }
    }

    #[tokio::test]
    async fn archive_delivery_reuses_node_stream_and_checks_remote_exit() {
        let archive = tempfile::NamedTempFile::new().unwrap();
        let bytes = vec![0xa7; 300_000];
        std::fs::write(archive.path(), &bytes).unwrap();
        let target = SshTarget::new("127.0.0.1", 22, "fixture", "");
        for exit_code in [0, 7] {
            let receiver = Receiver { received: Mutex::new(Vec::new()), exit_code };
            let result = load_archive(&receiver, &target, archive.path(), "verify-image", &|_| {}).await;
            assert_eq!(result.is_ok(), exit_code == 0);
            assert_eq!(*receiver.received.lock().unwrap(), bytes);
        }
    }

    #[tokio::test]
    async fn cached_delivery_rejects_credential_bearing_registry_url() {
        let ssh = crate::ssh::MockSshExec::new().with_rule("uname -m", 0, "aarch64");
        let target = SshTarget::new("127.0.0.1", 22, "fixture", "");
        assert!(deliver_cached(&ssh, &target, "docker.io/prom/node-exporter:v1.12.0", "http://fixture:secret@localhost:36113").await.is_err());
    }
}
