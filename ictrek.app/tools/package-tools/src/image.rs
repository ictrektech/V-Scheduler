use crate::feishu::{REGISTRY, ReleaseSheet, SCHEDULER};
use anyhow::{Context, Result, bail, ensure};
use std::{
    env,
    ffi::OsString,
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const USAGE: &str = "Usage: docker/build_image.sh --sheet AMD_with_cuda|ARM_with_cuda [--application-only <published-scheduler-image> [--with-node-manager|--with-modelinfer|--frontend-only|--catalog-only]] [--dry-run]";
const BUILDER: &str = "swr.cn-southwest-2.myhuaweicloud.com/ictrek/v-scheduler-rust-builder";
const MAX_LAYERS: u32 = 120;
const CLIENT_PLATFORMS: [&str; 4] = ["linux-amd64", "linux-arm64", "darwin-amd64", "darwin-arm64"];
const IMAGE_HUB_PUBLIC: &str = "docker/image-hub-public";
const FILES: [&str; 7] = [
    "/opt/v-scheduler/ui/index.html",
    "/opt/v-scheduler/ui/oauth-callback.html",
    "/opt/v-scheduler/feishu-inference-images.json",
    "/opt/v-scheduler/image-hub-ui/index.html",
    "/opt/v-scheduler/inference-ui/index.html",
    "/opt/v-scheduler/ui/frontend/src/gateway/playground-stream.wasm",
    "/opt/v-scheduler/image-hub-ui/image-hub.sh",
];

struct Options {
    sheet: String,
    profile: &'static str,
    arch: &'static str,
    base: Option<String>,
    target: &'static str,
    added_layers: u32,
    dry_run: bool,
}

fn repository() -> String {
    format!("{REGISTRY}/{SCHEDULER}")
}

fn options(arguments: &[OsString], gateway: bool) -> Result<Option<Options>> {
    let mut words = arguments
        .iter()
        .map(|word| word.to_str().context("invalid image build argument"));
    let mut sheet = None;
    let mut base = None;
    let mut dry_run = false;
    let mut node_manager = false;
    let mut modelinfer = false;
    let mut frontend = false;
    let mut catalog = false;
    while let Some(word) = words.next() {
        match word? {
            "--sheet" => {
                ensure!(sheet.is_none(), "one sheet per build invocation");
                sheet = Some(words.next().context("missing sheet")??);
            }
            "--application-only" => {
                ensure!(base.is_none(), "provide one published base image");
                base = Some(words.next().context("provide one published base image")??);
            }
            "--with-node-manager" => node_manager = true,
            "--with-modelinfer" => modelinfer = true,
            "--frontend-only" => frontend = true,
            "--catalog-only" => catalog = true,
            "--dry-run" => dry_run = true,
            "--component" if gateway => {
                ensure!(
                    matches!(words.next(), Some(Ok("backend"))),
                    "Router is part of the Scheduler backend"
                );
            }
            "-h" | "--help" => return Ok(None),
            _ => bail!("{USAGE}"),
        }
    }
    ensure!(
        base.is_some() || !(node_manager || modelinfer || frontend || catalog),
        "select --application-only for an incremental component build"
    );
    ensure!(
        !catalog || !(node_manager || modelinfer || frontend),
        "--catalog-only cannot be combined with other component selections"
    );
    ensure!(
        !frontend || !(node_manager || modelinfer),
        "--frontend-only cannot be combined with backend component builds"
    );
    let (sheet, profile, arch) = match sheet {
        Some("AMD_with_cuda") => ("AMD_with_cuda", "amd", "amd64"),
        Some("ARM_with_cuda") => ("ARM_with_cuda", "arm", "arm64"),
        _ => bail!("select an explicit supported sheet; no architecture auto-detection"),
    };
    let repository = repository();
    if let Some(base) = base {
        ensure!(
            base.starts_with(&format!("{repository}:{profile}_"))
                || base.starts_with(&format!("{repository}@sha256:")),
            "use a published Scheduler base for the matching architecture"
        );
    }
    let (target, added_layers) = if frontend {
        ("scheduler-frontend", 1)
    } else if catalog {
        ("scheduler-catalog-only", 2)
    } else if modelinfer {
        ("scheduler-with-modelinfer", 5)
    } else if node_manager {
        ("scheduler-with-node-manager", 3)
    } else {
        ("scheduler-application", 1)
    };
    Ok(Some(Options {
        sheet: sheet.into(),
        profile,
        arch,
        base: base.map(str::to_owned),
        target,
        added_layers,
        dry_run,
    }))
}

fn setting(name: &str) -> Option<String> {
    env::var(name).ok().filter(|value| !value.is_empty())
}

fn build_tag(profile: &str, date: &str, suffix: &str) -> Result<String> {
    let mut bytes = suffix.bytes();
    ensure!(
        suffix.len() <= 64
            && bytes.next().is_some_and(|b| b.is_ascii_alphanumeric())
            && bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_')),
        "invalid SCHEDULER_IMAGE_TAG_SUFFIX"
    );
    Ok(format!("{profile}_{date}_{suffix}"))
}

fn suffix() -> Result<String> {
    if let Some(value) = setting("SCHEDULER_IMAGE_TAG_SUFFIX") {
        return Ok(value);
    }
    let mut random = [0u8; 6];
    File::open("/dev/urandom")?.read_exact(&mut random)?;
    Ok(random.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn capture(command: &mut Command, description: &str) -> Result<String> {
    let output = command
        .output()
        .with_context(|| format!("run {description}"))?;
    ensure!(output.status.success(), "{description} failed");
    Ok(String::from_utf8(output.stdout)?.trim_end().to_owned())
}

fn run(command: &mut Command, description: &str) -> Result<()> {
    let status = command
        .status()
        .with_context(|| format!("run {description}"))?;
    ensure!(status.success(), "{description} failed");
    Ok(())
}

fn docker() -> Command {
    Command::new("docker")
}

fn stage(repo: &Path, destination: &Path) -> Result<()> {
    let mut pack = Command::new("tar")
        .args([
            "--exclude=.git",
            "--exclude=node_modules",
            "--exclude=target",
            "--exclude=dist",
            "--exclude=*.local.json",
            "--exclude=.env",
            "-cf",
            "-",
            "-C",
        ])
        .arg(repo)
        .arg(".")
        .stdout(Stdio::piped())
        .spawn()
        .context("open source tar stream")?;
    let extract = run(
        Command::new("tar")
            .args(["-xf", "-", "-C"])
            .arg(destination)
            .stdin(pack.stdout.take().unwrap()),
        "stage image sources",
    );
    ensure!(pack.wait()?.success(), "read image sources failed");
    extract
}

fn stage_image_hub_clients(artifacts: &Path, public: &Path, bootstrap: &Path) -> Result<()> {
    let clients = public.join("clients");
    fs::create_dir_all(&clients)?;
    for platform in CLIENT_PLATFORMS {
        let name = format!("image-hub-client-{platform}");
        let checksum_name = format!("{name}.sha256");
        let binary = artifacts.join(&name);
        let checksum = artifacts.join(&checksum_name);
        let declared = fs::read_to_string(&checksum)
            .with_context(|| format!("missing {checksum_name} from the Image Hub client build"))?;
        let expected = declared.split_whitespace().collect::<Vec<_>>();
        ensure!(
            expected.len() == 2
                && expected[1] == name
                && expected[0].len() == 64
                && expected[0]
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase()),
            "malformed checksum for {name}"
        );
        let digest = capture(
            Command::new("sha256sum").arg(&binary),
            "hash the Image Hub client binary",
        )?;
        ensure!(
            digest.split_whitespace().next() == Some(expected[0]),
            "checksum mismatch for {name}"
        );
        fs::copy(binary, clients.join(name))?;
        fs::copy(checksum, clients.join(checksum_name))?;
    }
    fs::copy(bootstrap, public.join("image-hub.sh"))?;
    Ok(())
}

fn inspect(image: &str, format: &str) -> Result<String> {
    capture(
        docker().args(["image", "inspect", "--format", format, image]),
        "Docker image inspection",
    )
}

fn layers(image: &str) -> Result<u32> {
    Ok(inspect(image, "{{len .RootFS.Layers}}")?.parse()?)
}

fn verify_runtime(image: &str, build: &Path, native_only: bool) -> Result<()> {
    run(
        docker()
            .args(["run", "--rm", "--network", "none", image, "--help"])
            .stdout(File::create(build.join("runtime-help.txt"))?),
        "Scheduler binary verification",
    )?;
    let stats = capture(
        docker()
            .args([
                "run",
                "--rm",
                "--network",
                "none",
                "--entrypoint",
                "/usr/bin/stat",
                image,
                "--printf",
                "%a %s\n",
            ])
            .args(FILES),
        "Scheduler frontend and catalog verification",
    )?;
    let entries: Vec<_> = stats.lines().collect();
    ensure!(
        entries.len() == FILES.len(),
        "Scheduler runtime file count mismatch"
    );
    for (index, (entry, path)) in entries.iter().zip(FILES).enumerate() {
        let (mode, size) = entry
            .split_once(' ')
            .context("missing runtime file metadata")?;
        ensure!(size.parse::<u64>()? > 0, "empty runtime file: {path}");
        if index == 2 {
            ensure!(mode == "400", "unexpected inference catalog permissions");
        }
    }
    if native_only {
        run(
            docker().args([
                "run",
                "--rm",
                "--network",
                "none",
                "--entrypoint",
                "/bin/sh",
                image,
                "-ec",
                "! command -v node && test ! -d /opt/v-scheduler/providers/node_modules",
            ]),
            "native Scheduler runtime verification",
        )?;
    }
    for (binary, flag) in [
        ("modelinfer", "--help"),
        ("scheduler-node-manager", "--help"),
        ("image-hub", "--version"),
        ("registry", "--version"),
        ("skopeo", "--version"),
    ] {
        run(
            docker()
                .args([
                    "run",
                    "--rm",
                    "--network",
                    "none",
                    "--entrypoint",
                    binary,
                    image,
                    flag,
                ])
                .stdout(Stdio::null()),
            &format!("{binary} verification"),
        )?;
    }
    Ok(())
}

pub(super) fn publish(repo: &Path, arguments: &[OsString], gateway: bool) -> Result<()> {
    let Some(options) = options(arguments, gateway)? else {
        println!("{USAGE}");
        return Ok(());
    };
    let date = capture(
        Command::new("date")
            .arg("+%Y%m%d")
            .env("TZ", "Asia/Shanghai"),
        "release date lookup",
    )?;
    let repository = repository();
    let tag = build_tag(options.profile, &date, &suffix()?)?;
    let image = format!("{repository}:{tag}");
    let home = PathBuf::from(
        env::var_os("HOME").context("HOME is required to locate the build directory")?,
    );
    let build = home
        .join("dev/build/V-Scheduler/images")
        .join(options.profile);
    let platform = format!("linux/{}", options.arch);
    if options.dry_run {
        println!(
            "profile={} platform={platform} component={SCHEDULER} image={image} sheet={} build={}",
            options.profile,
            options.sheet,
            build.display()
        );
        return Ok(());
    }
    ensure!(
        matches!(
            (env::consts::ARCH, options.arch),
            ("x86_64", "amd64") | ("aarch64", "arm64")
        ),
        "use a build host matching the selected profile"
    );
    let credentials = home.join(".feishu.json");
    ensure!(
        credentials.is_file(),
        "missing write-capable ~/.feishu.json"
    );
    let sheet = ReleaseSheet::open(&credentials, &options.sheet)?;
    fs::create_dir_all(&build)?;
    let context = tempfile::Builder::new()
        .prefix("context.")
        .tempdir_in(&build)?;
    stage(repo, context.path())?;
    if options.target != "scheduler-catalog-only" {
        let artifacts = setting("SCHEDULER_IMAGE_HUB_CLIENT_DIR")
            .context("set SCHEDULER_IMAGE_HUB_CLIENT_DIR to the four verified client artifacts")?;
        stage_image_hub_clients(
            Path::new(&artifacts),
            &context.path().join(IMAGE_HUB_PUBLIC),
            &context.path().join("docker/image-hub-client-bootstrap.sh"),
        )?;
    }
    let builder = setting("SCHEDULER_RUST_BUILD_IMAGE");
    let default_offline = builder.is_none();
    let builder = builder.unwrap_or_else(|| {
        format!(
            "{}:1.97-{}",
            setting("RUST_BUILDER_REPOSITORY")
                .as_deref()
                .unwrap_or(BUILDER),
            options.arch
        )
    });
    let offline = setting("SCHEDULER_CARGO_OFFLINE").map_or(default_offline, |value| value == "1");
    let mut command = docker();
    command.args([
        "buildx",
        "build",
        "--platform",
        &platform,
        "--load",
        "--provenance=false",
        "--sbom=false",
        "--build-arg",
        &format!("RUST_BUILD_IMAGE={builder}"),
    ]);
    for key in ["SCHEDULER_DEBIAN_IMAGE", "SCHEDULER_GO_BUILD_IMAGE"] {
        if let Some(value) = setting(key) {
            command.args(["--build-arg", &format!("{key}={value}")]);
        }
    }
    if options.target != "scheduler-frontend" {
        let secret = if setting("SCHEDULER_FEISHU_CATALOG_JSON").is_some() {
            "id=feishu_inference_catalog,env=SCHEDULER_FEISHU_CATALOG_JSON".into()
        } else {
            let credentials = setting("SCHEDULER_FEISHU_CATALOG_CREDENTIALS")
                .map_or_else(|| home.join(".feishu.read.json"), PathBuf::from);
            File::open(&credentials)
                .context("missing read-only inference catalog credentials (~/.feishu.read.json)")?;
            let mut arg = OsString::from("id=feishu_inference_catalog,src=");
            arg.push(credentials);
            arg
        };
        command
            .args(["--no-cache-filter", "scheduler-image-catalog", "--secret"])
            .arg(secret);
    }
    if offline {
        command.args(["--build-arg", "CARGO_OFFLINE=true"]);
    }
    if options.target == "scheduler-with-modelinfer"
        && setting("SCHEDULER_MODELINFER_CARGO_OFFLINE").as_deref() == Some("0")
    {
        command.args(["--build-arg", "MODELINFER_CARGO_OFFLINE=false"]);
    }
    if let Some(base) = options.base {
        ensure!(
            inspect(&base, "{{.Architecture}}")? == options.arch,
            "pull the published base image for the selected architecture"
        );
        ensure!(
            layers(&base)?.saturating_add(options.added_layers) <= MAX_LAYERS,
            "incremental build would exceed {MAX_LAYERS} filesystem layers; rebuild without --application-only"
        );
        command.args([
            "--target",
            options.target,
            "--build-arg",
            &format!("SCHEDULER_APPLICATION_BASE={base}"),
        ]);
    }
    println!(
        "[INFO] Rust builder: {builder} (offline={})",
        u8::from(offline)
    );
    run(
        command
            .arg("-f")
            .arg(context.path().join("docker/Dockerfile"))
            .args(["-t", &image])
            .arg(context.path()),
        "Scheduler image build",
    )?;
    let count = layers(&image)?;
    ensure!(
        count <= MAX_LAYERS,
        "image has {count} filesystem layers; rebuild without --application-only"
    );
    println!("[INFO] Verified image filesystem layers: {count}");
    verify_runtime(&image, &build, options.target != "scheduler-frontend")?;
    run(
        docker().args(["push", &image]),
        "Scheduler image publication",
    )?;
    run(
        docker()
            .args(["buildx", "imagetools", "inspect", "--raw", &image])
            .stdout(File::create(build.join("manifest.json"))?),
        "registry manifest verification",
    )?;
    sheet.record_scheduler(&repository, &date, &tag)?;
    println!("[INFO] Published and recorded {image} on {}", options.sheet);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stages_verified_client_artifacts_under_the_embedded_image_hub() {
        let temporary = tempfile::tempdir().unwrap();
        let artifacts = temporary.path().join("artifacts");
        let public = temporary.path().join("public");
        let bootstrap = temporary.path().join("bootstrap.sh");
        fs::create_dir(&artifacts).unwrap();
        fs::write(&bootstrap, "fixture bootstrap").unwrap();
        for platform in CLIENT_PLATFORMS {
            let name = format!("image-hub-client-{platform}");
            let file = artifacts.join(&name);
            fs::write(&file, platform).unwrap();
            let output = Command::new("sha256sum").arg(file).output().unwrap();
            let digest = std::str::from_utf8(&output.stdout)
                .unwrap()
                .split_whitespace()
                .next()
                .unwrap();
            fs::write(
                artifacts.join(format!("{name}.sha256")),
                format!("{digest}  {name}\n"),
            )
            .unwrap();
        }
        stage_image_hub_clients(&artifacts, &public, &bootstrap).unwrap();
        assert_eq!(
            fs::read_to_string(public.join("image-hub.sh")).unwrap(),
            "fixture bootstrap"
        );
        assert_eq!(
            fs::read_to_string(public.join("clients/image-hub-client-darwin-arm64")).unwrap(),
            "darwin-arm64"
        );
        fs::write(
            artifacts.join("image-hub-client-linux-arm64"),
            "different bytes",
        )
        .unwrap();
        assert!(stage_image_hub_clients(&artifacts, &public, &bootstrap).is_err());
    }

    #[test]
    fn gateway_compatibility_and_architecture_guards() {
        let base = format!("{}:arm_20261211_fixture", repository());
        let args: Vec<_> = [
            "--component",
            "backend",
            "--sheet",
            "ARM_with_cuda",
            "--application-only",
            &base,
            "--with-node-manager",
            "--with-modelinfer",
            "--dry-run",
        ]
        .into_iter()
        .map(OsString::from)
        .collect();
        let parsed = options(&args, true).unwrap().unwrap();
        assert_eq!(parsed.arch, "arm64");
        assert_eq!(parsed.target, "scheduler-with-modelinfer");
        assert_eq!(parsed.added_layers, 5);
        assert!(parsed.dry_run);
        assert!(options(&args, false).is_err());
        let mut wrong_arch = args;
        wrong_arch[3] = "AMD_with_cuda".into();
        assert!(options(&wrong_arch, true).is_err());
        assert_eq!(
            build_tag("arm", "20261211", "fixture.1").unwrap(),
            "arm_20261211_fixture.1"
        );
        assert!(build_tag("arm", "20261211", "bad/tag").is_err());
    }
}
