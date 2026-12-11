use anyhow::{Context, Result, bail, ensure};
use std::{env, fs, path::Path, process::Command};

const REPOSITORY: &str = "swr.cn-southwest-2.myhuaweicloud.com/ictrek/v-scheduler-rust-builder";
const MIRROR: &str = "sparse+https://rsproxy.cn/index/";

fn setting(name: &str, default: &str) -> String {
    env::var(name)
        .ok()
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| default.into())
}

fn arch() -> Result<&'static str> {
    match env::consts::ARCH {
        "x86_64" => Ok("amd64"),
        "aarch64" => Ok("arm64"),
        value => bail!("unsupported architecture: {value}"),
    }
}

fn prepare(repo: &Path, context: &Path, version: &str, mirror: &str) -> Result<()> {
    ensure!(
        !version.is_empty()
            && version
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b)),
        "invalid Rust image version"
    );
    let cargo = serde_json::to_string(mirror)?;
    fs::write(
        context.join("cargo-config.toml"),
        format!(
            r#"[source.crates-io]
replace-with = "mirror"

[source.mirror]
registry = {cargo}

[net]
retry = 5
"#
        ),
    )?;
    fs::write(
        context.join("Dockerfile"),
        format!(
            r#"FROM rust:{version}-bookworm
COPY cargo-config.toml /usr/local/cargo/config.toml
WORKDIR /fetch
COPY Cargo.toml Cargo.lock ./
RUN rustup target add wasm32-unknown-unknown
RUN mkdir -p src && printf 'fn main() {{}}\n' > src/main.rs && cargo fetch --locked && cd / && rm -rf /fetch
"#
        ),
    )?;
    for name in ["Cargo.toml", "Cargo.lock"] {
        fs::copy(repo.join("backend").join(name), context.join(name))?;
    }
    Ok(())
}

fn docker(args: &[&str], failure: &str) -> Result<()> {
    let status = Command::new("docker")
        .args(args)
        .status()
        .context("run Docker")?;
    ensure!(status.success(), "{failure}");
    Ok(())
}

pub(super) fn publish(repo: &Path) -> Result<()> {
    let version = setting("RUST_VERSION", "1.97");
    let repo_ref = setting("RUST_BUILDER_REPOSITORY", REPOSITORY);
    let arch = arch()?;
    let image = format!("{repo_ref}:{version}-{arch}");
    let platform = format!("linux/{arch}");
    let home = env::var_os("HOME").context("HOME is required to locate the build directory")?;
    let build = env::var_os("SCHEDULER_BUILD_DIR")
        .filter(|value| !value.is_empty())
        .map_or_else(
            || Path::new(&home).join("dev/build/V-Scheduler"),
            Into::into,
        );
    fs::create_dir_all(&build)?;
    let context = tempfile::Builder::new()
        .prefix("rust-builder.")
        .tempdir_in(build)?;
    prepare(
        repo,
        context.path(),
        &version,
        &setting("RUST_BUILDER_CRATES_MIRROR", MIRROR),
    )?;
    let context_path = context
        .path()
        .to_str()
        .context("builder context path is not UTF-8")?;
    println!("Building {image}");
    docker(
        &[
            "build",
            "--platform",
            &platform,
            "--provenance=false",
            "--sbom=false",
            "-t",
            &image,
            context_path,
        ],
        "Rust builder image build failed",
    )?;
    docker(
        &[
            "run",
            "--rm",
            "--network",
            "none",
            &image,
            "cargo",
            "--version",
        ],
        "Cargo verification failed",
    )?;
    let target = Command::new("docker")
        .args([
            "run",
            "--rm",
            "--network",
            "none",
            &image,
            "rustup",
            "target",
            "list",
            "--installed",
        ])
        .output()?;
    ensure!(
        target.status.success()
            && String::from_utf8_lossy(&target.stdout)
                .lines()
                .any(|line| line == "wasm32-unknown-unknown"),
        "WebAssembly toolchain verification failed"
    );
    docker(&["push", &image], "Rust builder image publication failed")?;
    println!("Published {image}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builder_includes_locked_dependencies_and_browser_target() {
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let work = tempfile::tempdir().unwrap();
        prepare(&source, work.path(), "1.97", MIRROR).unwrap();
        let dockerfile = fs::read_to_string(work.path().join("Dockerfile")).unwrap();
        assert!(dockerfile.contains("FROM rust:1.97-bookworm"));
        assert!(dockerfile.contains("rustup target add wasm32-unknown-unknown"));
        assert!(dockerfile.contains("cargo fetch --locked"));
        assert_eq!(
            fs::read(work.path().join("Cargo.lock")).unwrap(),
            fs::read(source.join("backend/Cargo.lock")).unwrap()
        );
    }
}
