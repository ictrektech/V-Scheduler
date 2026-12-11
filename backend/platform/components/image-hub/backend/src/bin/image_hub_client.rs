use image_hub::skopeo::{ImageRef, parse_image_ref};
use std::{
    env,
    ffi::{OsStr, OsString},
    io::{self, ErrorKind},
    net::{Ipv4Addr, SocketAddr},
    process::Stdio,
    time::Duration,
};
use tokio::{
    net::{TcpListener, TcpStream},
    process::Command,
    signal::unix::{SignalKind, signal},
    task::{JoinHandle, JoinSet},
};

const HELP: &str =
    "image-hub-client [--ih-addr HOST:PORT] pull|push IMAGE[:TAG] [--] [Docker options]

The registry address may also be set in IH_ADDR. Images retain their original
registry, repository and tag. A remote registry is reached through a temporary
IPv4 loopback listener. Use it with a Docker daemon on this machine.
IH_LOCAL_PORT requests the initial loopback port. IH_MAX_PORT_TRIES defaults to
20. IH_DOCKER_ARGS adds whitespace-separated Docker options.
IH_SOCAT_TIMEOUT sets the transfer listener lifetime in seconds (default 900).";

#[derive(Debug, Clone, Copy, PartialEq)]
enum Operation {
    Pull,
    Push,
}

#[derive(Debug)]
struct Options {
    operation: Operation,
    address: String,
    image: ImageRef,
    docker: Vec<OsString>,
}

#[derive(Debug)]
struct Failure {
    code: i32,
    reason: String,
}

impl Failure {
    fn new(code: i32, reason: impl Into<String>) -> Self {
        Self {
            code,
            reason: reason.into(),
        }
    }
}

fn parse(
    mut args: impl Iterator<Item = OsString>,
    default_address: Option<String>,
    extra: &str,
) -> Result<Option<Options>, Failure> {
    let invalid = |reason| Failure::new(2, reason);
    let mut address = default_address;
    let operation = loop {
        let arg = args.next().ok_or_else(|| invalid("请选择 pull 或 push"))?;
        match arg.to_str() {
            Some("-h" | "--help") => return Ok(None),
            Some("--ih-addr") => address = args.next().and_then(|value| value.into_string().ok()),
            Some(arg) if arg.starts_with("--ih-addr=") => {
                address = arg.strip_prefix("--ih-addr=").map(str::to_owned)
            }
            Some("pull") => break Operation::Pull,
            Some("push") => break Operation::Push,
            _ => return Err(invalid("无法识别参数")),
        }
    };
    let (address, _) = registry_address(
        address
            .as_deref()
            .ok_or_else(|| invalid("缺少镜像仓库地址"))?,
    )?;
    let mut image = args.next();
    if image.as_deref() == Some(OsStr::new("--")) {
        image = args.next();
    }
    let image = image
        .and_then(|image| image.into_string().ok())
        .ok_or_else(|| invalid("缺少镜像名"))?;
    let image = parse_image_ref(&image).map_err(|error| Failure::new(2, error.to_string()))?;
    let mut docker: Vec<_> = args.collect();
    if docker.first().is_some_and(|arg| arg == "--") {
        docker.remove(0);
    }
    docker.extend(extra.split_whitespace().map(OsString::from));
    Ok(Some(Options {
        operation,
        address,
        image,
        docker,
    }))
}

fn registry_address(value: &str) -> Result<(String, bool), Failure> {
    let invalid = || Failure::new(2, "镜像仓库地址应为 HOST:PORT 或 [IPv6]:PORT");
    let (host, port) = value.rsplit_once(':').ok_or_else(invalid)?;
    let port = port
        .parse::<u16>()
        .ok()
        .filter(|port| *port > 0)
        .ok_or_else(invalid)?;
    let ipv6 = host
        .strip_prefix('[')
        .and_then(|host| host.strip_suffix(']'));
    let valid = if let Some(ipv6) = ipv6 {
        ipv6.parse::<std::net::Ipv6Addr>().is_ok()
    } else {
        !host.is_empty()
            && host
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b".-_".contains(&byte))
    };
    if !valid {
        return Err(invalid());
    }
    let local = host.parse::<Ipv4Addr>().is_ok_and(|ip| ip.is_loopback());
    Ok((format!("{host}:{port}"), local))
}

struct Relay(JoinHandle<()>);

impl Relay {
    async fn open(
        endpoint: String,
        port: Option<u16>,
        attempts: u16,
        lifetime: Duration,
    ) -> Result<(String, Self), Failure> {
        let mut listener = None;
        let first = port.unwrap_or(0);
        for offset in 0..attempts {
            let Some(candidate) = first.checked_add(offset) else {
                break;
            };
            if let Ok(bound) =
                TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, candidate))).await
            {
                listener = Some(bound);
                break;
            }
        }
        let listener = listener.ok_or_else(|| Failure::new(3, "找不到可用的本地端口"))?;
        let local = listener
            .local_addr()
            .map_err(|error| Failure::new(3, error.to_string()))?
            .to_string();
        let task = tokio::spawn(async move {
            let _ = tokio::time::timeout(lifetime, relay_connections(listener, endpoint)).await;
        });
        Ok((local, Self(task)))
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.0.abort();
    }
}

async fn relay_connections(listener: TcpListener, endpoint: String) {
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            _ = connections.join_next(), if !connections.is_empty() => {},
            incoming = listener.accept() => {
                let Ok((mut inbound, _)) = incoming else { return; };
                let endpoint = endpoint.clone();
                connections.spawn(async move {
                    if let Ok(mut outbound) = TcpStream::connect(endpoint).await {
                        let _ = tokio::io::copy_bidirectional(&mut inbound,&mut outbound).await;
                    }
                });
            }
        }
    }
}

fn docker() -> Command {
    let mut command = Command::new("docker");
    command.kill_on_drop(true);
    command
}

fn docker_failure(error: io::Error) -> Failure {
    let code = if error.kind() == ErrorKind::NotFound {
        4
    } else {
        1
    };
    Failure::new(code, format!("无法运行 Docker：{error}"))
}

async fn run_docker(command: &mut Command) -> Result<(), Failure> {
    use std::os::unix::process::ExitStatusExt;
    let result = command.status().await.map_err(docker_failure)?;
    if result.success() {
        return Ok(());
    }
    let code = result
        .code()
        .or_else(|| result.signal().map(|signal| 128 + signal))
        .unwrap_or(1);
    Err(Failure::new(code, "Docker 命令执行失败"))
}

async fn inspect_tag(reference: &str) -> Result<Option<String>, Failure> {
    let output = docker()
        .args(["image", "inspect", "--format", "{{.Id}}", reference])
        .stderr(Stdio::null())
        .output()
        .await
        .map_err(docker_failure)?;
    if output.status.success() {
        Ok(Some(
            String::from_utf8_lossy(&output.stdout).trim().to_owned(),
        ))
    } else {
        Ok(None)
    }
}

async fn require_local_image(reference: &ImageRef) -> Result<(), Failure> {
    if inspect_tag(&reference.reference()).await?.is_some() {
        return Ok(());
    }
    eprintln!(
        "[image-hub] 本地未找到 {}，正在检查该仓库的本地标签。",
        reference.reference()
    );
    run_docker(
        &mut docker()
            .args(["image", "ls", "--format", "{{.Repository}}:{{.Tag}}"])
            .arg(reference.upstream_repository()),
    )
    .await?;
    Err(Failure::new(5, "本地镜像缺失，请核对仓库与标签"))
}

async fn restore_tag(bounce: &str, previous: Option<&str>) {
    let mut command = docker();
    if let Some(previous) = previous {
        command.args(["tag", previous, bounce]);
    } else {
        command.args(["rmi", bounce]);
    }
    let _ = tokio::time::timeout(
        Duration::from_secs(5),
        command.stdout(Stdio::null()).stderr(Stdio::null()).status(),
    )
    .await;
}

async fn interrupt() -> Result<i32, Failure> {
    let setup = |kind| signal(kind).map_err(|error| Failure::new(1, error.to_string()));
    let mut int = setup(SignalKind::interrupt())?;
    let mut term = setup(SignalKind::terminate())?;
    let mut hangup = setup(SignalKind::hangup())?;
    let mut quit = setup(SignalKind::quit())?;
    Ok(tokio::select! {
        _ = int.recv() => 130,
        _ = term.recv() => 143,
        _ = hangup.recv() => 129,
        _ = quit.recv() => 131,
    })
}

fn positive_env<T: std::str::FromStr + PartialEq + Default>(
    key: &str,
    default: T,
) -> Result<T, Failure> {
    env::var(key)
        .ok()
        .filter(|value| !value.is_empty())
        .map_or(Ok(default), |value| {
            value
                .parse()
                .ok()
                .filter(|value| *value != T::default())
                .ok_or_else(|| Failure::new(2, format!("无效的 {key}")))
        })
}

async fn transfer(options: Options) -> Result<(), Failure> {
    let upstream = options.image.reference();
    if options.operation == Operation::Push {
        require_local_image(&options.image).await?;
    }
    let (address, local) = registry_address(&options.address)?;
    let (endpoint, _relay) = if local {
        (address, None)
    } else {
        let port = positive_env("IH_LOCAL_PORT", 0u16)?;
        let attempts = positive_env("IH_MAX_PORT_TRIES", 20u16)?;
        let lifetime = Duration::from_secs(positive_env("IH_SOCAT_TIMEOUT", 900u64)?);
        let (local, relay) = Relay::open(
            address.clone(),
            (port > 0).then_some(port),
            attempts,
            lifetime,
        )
        .await?;
        println!("[image-hub] {local} → {address}");
        (local, Some(relay))
    };
    let bounce = options.image.dest_ref(&endpoint);
    let previous = inspect_tag(&bounce).await?;
    let transfer = async {
        println!("[image-hub] {} ↔ {}", upstream, bounce);
        match options.operation {
            Operation::Pull => {
                run_docker(docker().arg("pull").args(&options.docker).arg(&bounce)).await?;
                run_docker(docker().args(["tag", &bounce, &upstream])).await
            }
            Operation::Push => {
                run_docker(docker().args(["tag", &upstream, &bounce])).await?;
                run_docker(docker().arg("push").args(&options.docker).arg(&bounce)).await
            }
        }
    };
    let result = tokio::select! {
        biased;
        signal = interrupt() => signal.and_then(|code| Err(Failure::new(code,"传输已中断"))),
        result = transfer => result,
    };
    restore_tag(&bounce, previous.as_deref()).await;
    result
}

#[tokio::main]
async fn main() {
    let result = match parse(
        env::args_os().skip(1),
        env::var("IH_ADDR").ok(),
        &env::var("IH_DOCKER_ARGS").unwrap_or_default(),
    ) {
        Ok(Some(options)) => transfer(options).await,
        Ok(None) => {
            println!("{HELP}");
            Ok(())
        }
        Err(error) => Err(error),
    };
    if let Err(error) = result {
        eprintln!("[image-hub] {}", error.reason);
        if error.code == 2 {
            eprintln!("{HELP}");
        }
        std::process::exit(error.code);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[test]
    fn normalizes_image_address_and_preserves_argument_boundaries() {
        let options = parse(
            [
                "--ih-addr",
                "[2001:db8::1]:19913",
                "pull",
                "alpine:3",
                "--",
                "--platform",
                "linux/arm64",
            ]
            .into_iter()
            .map(OsString::from),
            Some("ignored:12".into()),
            "--quiet",
        )
        .unwrap()
        .unwrap();
        assert_eq!(options.address, "[2001:db8::1]:19913");
        assert_eq!(options.image.reference(), "docker.io/library/alpine:3");
        assert_eq!(options.docker, ["--platform", "linux/arm64", "--quiet"]);
        assert!(registry_address("https://example.com:19913").is_err());
        assert!(registry_address("192.0.2.1:0").is_err());
        assert_eq!(registry_address("127.0.0.2:19913").unwrap().1, true);
    }

    #[tokio::test]
    async fn selects_another_loopback_port_and_relays_bidirectional_data() {
        let occupied = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let remote = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let remote_addr = remote.local_addr().unwrap();
        let upstream = tokio::spawn(async move {
            let (mut connection, _) = remote.accept().await.unwrap();
            let mut input = String::new();
            connection.read_to_string(&mut input).await.unwrap();
            assert_eq!(input, "registry request");
            connection.write_all(b"registry response").await.unwrap();
        });
        let blocked_port = occupied.local_addr().unwrap().port();
        let (address, relay) = Relay::open(
            remote_addr.to_string(),
            Some(blocked_port),
            20,
            Duration::from_secs(10),
        )
        .await
        .unwrap();
        assert!(address.starts_with("127.0.0.1:"));
        assert_ne!(address, occupied.local_addr().unwrap().to_string());
        let mut client = TcpStream::connect(&address).await.unwrap();
        client.write_all(b"registry request").await.unwrap();
        client.shutdown().await.unwrap();
        let mut response = String::new();
        client.read_to_string(&mut response).await.unwrap();
        assert_eq!(response, "registry response");
        upstream.await.unwrap();
        drop(relay);
        tokio::time::timeout(Duration::from_secs(2), async {
            while TcpStream::connect(&address).await.is_ok() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
    }
}
