use crate::is_version;
use anyhow::{Context, Result, bail, ensure};
use reqwest::{
    Url,
    blocking::{Client, Response},
    header::{COOKIE, HOST, LOCATION, SET_COOKIE},
    redirect::Policy,
};
use serde::Deserialize;
use std::io::Write;
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::Duration,
};

const PORT: &str = "32222";
const FORWARD: &str = "127.0.0.1:18899:127.0.0.1:18090";
const URL: &str = "http://127.0.0.1:18899";
const ASKPASS: &str = "VOS_PACKAGE_ASKPASS";

pub(super) fn askpass_requested() -> bool {
    env::var(ASKPASS).as_deref() == Ok("1")
}

pub(super) fn askpass() -> Result<()> {
    println!(
        "{}",
        env::var("APPSTORE_TOKEN").context("APPSTORE_TOKEN is not configured")?
    );
    Ok(())
}

struct Tunnel {
    _directory: tempfile::TempDir,
    socket: PathBuf,
    target: String,
}

impl Tunnel {
    fn open() -> Result<Self> {
        let host = env::var("APPSTORE_IP")
            .ok()
            .filter(|host| !host.is_empty())
            .context("APPSTORE_IP is not configured")?;
        ensure!(
            host.bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"-.:".contains(&byte))
                && !host.starts_with('-'),
            "invalid APPSTORE_IP"
        );
        ensure!(
            env::var("APPSTORE_TOKEN").is_ok_and(|token| !token.is_empty()),
            "APPSTORE_TOKEN is not configured"
        );
        let runner_temp = env::var_os("RUNNER_TEMP")
            .map(PathBuf::from)
            .unwrap_or_else(env::temp_dir);
        let directory = tempfile::Builder::new()
            .prefix("v-scheduler-appstore-")
            .tempdir_in(runner_temp)?;
        let known_hosts = directory.path().join("known_hosts");
        fs::write(&known_hosts, env::var("APPSTORE_KNOWN_HOSTS")?)?;
        let tunnel = Self {
            socket: directory.path().join("ssh"),
            _directory: directory,
            target: format!("tunneluser@{host}"),
        };
        let mut hosts_option = std::ffi::OsString::from("UserKnownHostsFile=");
        hosts_option.push(&known_hosts);
        let status = Command::new("ssh")
            .env(ASKPASS, "1")
            .env("SSH_ASKPASS", env::current_exe()?)
            .env("SSH_ASKPASS_REQUIRE", "force")
            .env("DISPLAY", ":0")
            .args(["-M", "-S"])
            .arg(&tunnel.socket)
            .args([
                "-f",
                "-N",
                "-L",
                FORWARD,
                "-p",
                PORT,
                "-o",
                "BatchMode=no",
                "-o",
                "ExitOnForwardFailure=yes",
                "-o",
                "PreferredAuthentications=password",
                "-o",
                "PubkeyAuthentication=no",
                "-o",
                "ServerAliveInterval=30",
                "-o",
                "ServerAliveCountMax=3",
                "-o",
                "ConnectTimeout=15",
                "-o",
                "StrictHostKeyChecking=yes",
                "-o",
            ])
            .arg(hosts_option)
            .arg(&tunnel.target)
            .stdin(Stdio::null())
            .status()
            .context("open VOS App Store SSH tunnel")?;
        ensure!(status.success(), "VOS App Store SSH tunnel failed");
        for _ in 0..30 {
            let ready = Command::new("curl")
                .args(["-fsS", "--max-time", "2", &format!("{URL}/healthz")])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .context("check VOS App Store health")?;
            if ready.success() {
                return Ok(tunnel);
            }
            ensure!(
                tunnel.control("check"),
                "VOS App Store SSH tunnel exited before becoming ready"
            );
            thread::sleep(Duration::from_secs(1));
        }
        bail!("VOS App Store SSH tunnel did not become ready")
    }

    fn control(&self, operation: &str) -> bool {
        Command::new("ssh")
            .args(["-S"])
            .arg(&self.socket)
            .args(["-O", operation, "-p", PORT, &self.target])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    }
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        self.control("exit");
    }
}

fn package_path(app: &Path, version: &str) -> Result<PathBuf> {
    ensure!(
        is_version(version)
            && version
                .split('.')
                .all(|part| part.len() == 1 || !part.starts_with('0')),
        "invalid release version"
    );
    Ok(app
        .join("dist")
        .join(format!("v_scheduler_{version}_pull.tar")))
}

pub(super) fn build_package(app: &Path, version: &str) -> Result<()> {
    let package = package_path(app, version)?;
    ensure!(
        fs::read_to_string(app.join("VERSION"))?.trim() == version,
        "release tag does not match ictrek.app/VERSION"
    );
    let status = Command::new(env::current_exe()?)
        .arg("package")
        .arg(app)
        .env_remove("VOS_DEPENDENCY_CATALOG_URL")
        .env("PACKAGE_VERSION", version)
        .env_remove("APPSTORE_TOKEN")
        .status()
        .context("build the VOS pull package")?;
    ensure!(
        status.success() && package.is_file(),
        "VOS pull package build failed"
    );
    Ok(())
}

#[derive(Deserialize)]
struct PublishReply {
    code: i64,
    data: Option<Published>,
}

#[derive(Deserialize)]
struct Published {
    channel: String,
    status: String,
    app_id: String,
    version: String,
}

fn confirm_publish(response: &[u8], version: &str, app_id: &str) -> Result<Published> {
    let reply: PublishReply =
        serde_json::from_slice(response).context("invalid VOS App Store publish response")?;
    ensure!(
        reply.code == 0,
        "VOS App Store rejected package (code {})",
        reply.code
    );
    let published = reply
        .data
        .context("VOS App Store did not return the published package identity")?;
    ensure!(
        published.app_id == app_id
            && published.version == version
            && published.status == "published"
            && published.channel == "stable",
        "VOS App Store returned a different app or version"
    );
    Ok(published)
}

fn upload(store: &str, package: &Path, cookie: &str) -> Result<Vec<u8>> {
    let mut part = std::ffi::OsString::from("package=@");
    part.push(package);
    let mut child = Command::new("curl")
        .args([
            "-q",
            "-fsS",
            "--noproxy",
            "*",
            "--max-time",
            "300",
            "-H",
            "@-",
            "-F",
        ])
        .arg(part)
        .args(["-F", "force=false", "-F", "channel=stable"])
        .arg(format!("{store}{APPS}"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    writeln!(child.stdin.take().unwrap(), "Cookie: {cookie}")?;
    let output = child.wait_with_output()?;
    ensure!(output.status.success(), "App Store upload failed");
    Ok(output.stdout)
}

const APPS: &str = "/api/v1/repositories/apps-prod/appstore/apps";
const CONSOLE: &str = "https://console.ictrek.com";

fn redirect(response: Response, expected: &str) -> Result<Url> {
    ensure!(response.status().is_redirection(), "OIDC redirect missing");
    let url = Url::parse(
        response
            .headers()
            .get(LOCATION)
            .context("missing Location")?
            .to_str()?,
    )?;
    ensure!(
        url.as_str().split('?').next() == Some(expected),
        "unexpected OIDC destination"
    );
    Ok(url)
}

fn cookie(response: &Response, name: &str) -> Result<String> {
    response
        .headers()
        .get_all(SET_COOKIE)
        .iter()
        .filter_map(|x| x.to_str().ok())
        .filter_map(|v| v.split(';').next())
        .find(|v| v.starts_with(name) && v.len() > name.len())
        .map(str::to_owned)
        .context("missing login cookie")
}

fn login(client: &Client) -> Result<String> {
    let host = format!("{}:18090", env::var("APPSTORE_IP")?);
    let start = client
        .get(format!("{URL}/api/auth/login"))
        .header(HOST, &host)
        .send()?;
    let authorize = redirect(start, &format!("{CONSOLE}/oauth/authorize"))?;
    let response=client.post(format!("{CONSOLE}/api/auth/login")).json(&serde_json::json!({
        "username":env::var("VOS_CONSOLE_USERNAME")?,"password":env::var("VOS_CONSOLE_PASSWORD")?
    })).send()?.error_for_status()?;
    let session = cookie(&response, "vos_console_session=")?;
    let result = client
        .get(authorize)
        .header(COOKIE, session)
        .send()
        .map_err(|e| e.without_url())?;
    let callback = redirect(result, &format!("http://{host}/api/auth/callback"))?;
    ensure!(
        callback.query_pairs().any(|(k, _)| k == "code"),
        "Console declined authorization"
    );
    let response = client
        .get(format!("{URL}/api/auth/callback"))
        .query(&callback.query_pairs().collect::<Vec<_>>())
        .header(HOST, host)
        .send()
        .map_err(|e| e.without_url())?;
    cookie(&response, "vam_session=")
}

pub(super) fn publish(app: &Path, version: &str) -> Result<()> {
    let package = package_path(app, version)?;
    publish_asset(&package, "com.ictrek.v-scheduler", version)
}

#[derive(Deserialize)]
struct Identity {
    id: String,
    version: String,
}

fn checked_version(manifest: &[u8], app_id: &str, release: &str) -> Result<String> {
    let identity: Identity = serde_yaml::from_slice(manifest)?;
    ensure!(
        identity.id == app_id
            && regex::Regex::new(r"^com[.]ictrek[.][a-z0-9-]+$")?.is_match(app_id),
        "unexpected application ID"
    );
    let version = identity.version;
    let build_suffix = matches!(app_id, "com.ictrek.map-tiles" | "com.ictrek.ai-album")
        && version
            .strip_prefix(release)
            .is_some_and(|s| s.starts_with('-'));
    ensure!(
        (version == release || build_suffix)
            && regex::Regex::new(r"^[0-9]+[.][0-9]+[.][0-9]+[a-zA-Z0-9.+-]*$")?.is_match(&version),
        "manifest and release versions disagree"
    );
    Ok(version)
}

pub(super) fn package_version(package: &Path, app_id: &str, release: &str) -> Result<String> {
    // Stream the nested archive without extracting untrusted paths onto the runner.
    let mut outer = Command::new("tar")
        .arg("-xOf")
        .arg(package)
        .args(["--no-wildcards", "--no-anchored", "app.tar.gz"])
        .stdout(Stdio::piped())
        .spawn()?;
    let manifest = Command::new("tar")
        .args([
            "-xzOf",
            "-",
            "--no-wildcards",
            "--no-anchored",
            "manifest.yml",
        ])
        .stdin(outer.stdout.take().unwrap())
        .output()?;
    ensure!(
        outer.wait()?.success() && manifest.status.success(),
        "could not read package manifest"
    );
    checked_version(&manifest.stdout, app_id, release)
}

pub(super) fn publish_asset(package: &Path, app_id: &str, release: &str) -> Result<()> {
    let version = package_version(package, app_id, release)?;
    let version = version.as_str();
    let retire = env::var("RETIRE_LEGACY").as_deref() == Ok("true");
    ensure!(
        !retire
            || (app_id == "com.ictrek.v-octop"
                && env::var("GITHUB_EVENT_NAME").as_deref() == Ok("workflow_dispatch")
                && env::var("GITHUB_REPOSITORY").as_deref() == Ok("ictrektech/v-octop")),
        "invalid legacy retirement request"
    );
    ensure!(package.is_file(), "published pull package is missing");
    let _tunnel = Tunnel::open()?;
    let client = Client::builder()
        .redirect(Policy::none())
        .no_proxy()
        .timeout(Duration::from_secs(30))
        .build()?;
    let session = login(&client)?;
    let result = (|| -> Result<Published> {
        let result = confirm_publish(&upload(URL, package, &session)?, version, app_id)?;
        let reply: serde_json::Value = client
            .get(format!("{URL}{APPS}/{}/{version}", result.app_id))
            .header(COOKIE, &session)
            .send()?
            .error_for_status()?
            .json()?;
        let detail = &reply["data"];
        ensure!(
            reply["code"] == 0
                && detail["id"] == result.app_id
                && detail["current_version"] == version
                && detail["releases"].as_array().is_some_and(|rows| rows
                    .iter()
                    .any(|row| row["version"] == version && row["channel"] == "stable")),
            "published app detail did not match stable release"
        );
        let archive = Command::new("tar")
            .arg("-xOf")
            .arg(package)
            .args(["--no-wildcards", "--no-anchored", "app.tar.gz"])
            .output()?;
        ensure!(
            archive.status.success() && !archive.stdout.is_empty(),
            "empty VOS archive"
        );
        let download = client
            .get(format!(
                "{URL}/repository/apps-prod/apps/{app_id}/{version}/app.tar.gz"
            ))
            .send()?
            .error_for_status()?
            .bytes()?;
        ensure!(
            download.as_ref() == archive.stdout.as_slice(),
            "store download differs from GitHub package"
        );
        if retire {
            let legacy = format!("{URL}{APPS}/com.ictrek.v-agent");
            let reply: serde_json::Value = client
                .delete(format!("{legacy}?all=true"))
                .header(COOKIE, &session)
                .send()?
                .json()?;
            ensure!(
                matches!(reply["code"].as_i64(), Some(0 | 20407)),
                "legacy retirement failed"
            );
            let after: serde_json::Value =
                client.get(legacy).header(COOKIE, &session).send()?.json()?;
            ensure!(after["code"] == 20407, "legacy entry still present");
        }
        Ok(result)
    })();
    let logout = client
        .post(format!("{URL}/api/auth/logout"))
        .header(COOKIE, session)
        .send()?;
    ensure!(logout.status().is_success(), "App Store logout failed");
    let result = result?;
    println!(
        "Published {}@{} to VOS App Store",
        result.app_id, result.version
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::TcpListener,
    };

    #[test]
    fn validates_package_name_and_accepts_only_the_requested_release() {
        assert_eq!(
            package_path(Path::new("ictrek.app"), "1.0.20").unwrap(),
            Path::new("ictrek.app/dist/v_scheduler_1.0.20_pull.tar")
        );
        for rejected in ["01.0.20", "../1.0.20", "1.0.20-rc1", "1.0.٢٠"] {
            assert!(package_path(Path::new("ictrek.app"), rejected).is_err());
        }
        let ready = br#"{"code":0,"data":{"app_id":"com.ictrek.v-scheduler","version":"1.0.20","channel":"stable","status":"published"}}"#;
        assert!(confirm_publish(ready, "1.0.20", "com.ictrek.v-scheduler").is_ok());
        assert!(confirm_publish(ready, "1.0.21", "com.ictrek.v-scheduler").is_err());
        assert!(confirm_publish(br#"{"code":1}"#, "1.0.20", "com.ictrek.v-scheduler").is_err());
        assert!(confirm_publish(br#"{"code":0}"#, "1.0.20", "com.ictrek.v-scheduler").is_err());
    }

    #[test]
    fn binds_manifest_to_app_and_release() {
        let m = b"id: com.ictrek.map-tiles\nversion: 1.2.3-20261221.1.abc\n";
        assert!(checked_version(m, "com.ictrek.map-tiles", "1.2.3").is_ok());
        assert!(checked_version(m, "com.ictrek.map-tiles", "1.2.4").is_err());
        assert!(checked_version(m, "com.ictrek.pgv", "1.2.3").is_err());
    }

    #[test]
    fn uploads_stable_once_without_overwriting() {
        let root = tempfile::tempdir_in(env::temp_dir()).unwrap();
        let package = root.path().join("fixture.tar");
        fs::write(&package, "fixture-package").unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = thread::spawn(move || {
            let (mut connection, _) = listener.accept().unwrap();
            connection
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut stream = BufReader::new(&mut connection);
            let mut line = String::new();
            stream.read_line(&mut line).unwrap();
            assert!(line.starts_with("POST /api/v1/repositories/apps-prod/appstore/apps "));
            let mut length = 0;
            loop {
                line.clear();
                stream.read_line(&mut line).unwrap();
                if line == "\r\n" || line.is_empty() {
                    break;
                }
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap();
                }
            }
            let mut body = vec![0; length];
            stream.read_exact(&mut body).unwrap();
            let body = String::from_utf8(body).unwrap();
            assert!(body.contains("name=\"package\"; filename=\"fixture.tar\""));
            assert!(body.contains("fixture-package"));
            assert!(body.contains("name=\"force\"\r\n\r\nfalse"));
            assert!(body.contains("name=\"channel\"\r\n\r\nstable"));
            let status = "200 OK";
            let reply = r#"{"code":0,"data":{"app_id":"com.ictrek.v-scheduler","version":"1.0.20","channel":"stable","status":"published"}}"#;
            write!(
                connection,
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                reply.len()
            )
            .unwrap();
        });
        let published = confirm_publish(
            &upload(&base, &package, "vam_session=fixture").unwrap(),
            "1.0.20",
            "com.ictrek.v-scheduler",
        )
        .unwrap();
        assert_eq!(published.version, "1.0.20");
        server.join().unwrap();
    }
}
