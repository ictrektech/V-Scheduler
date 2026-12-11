use anyhow::{Context, Result, bail, ensure};
use std::{
    env, fs,
    net::{Ipv4Addr, Ipv6Addr},
    os::unix::process::CommandExt,
    path::Path,
    process::Command,
    time::Duration,
};

const CONFIG: &str = "/etc/keepalived/keepalived.conf";
const DATA: &str = "/var/lib/keepalived";
const BIN: &str = "/usr/local/bin/v-scheduler";

fn setting(key: &str, default: &str) -> String {
    env::var(key)
        .ok()
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| default.to_owned())
}

fn interface_for(node: Ipv4Addr) -> Result<String> {
    let specified = setting("KEEPALIVED_INTERFACE", "");
    if !specified.is_empty() {
        return Ok(specified);
    }
    let addresses = Command::new("ip")
        .args(["-o", "-4", "addr", "show"])
        .output()?;
    let node = node.to_string();
    let addresses = String::from_utf8(addresses.stdout)?;
    for row in addresses.lines() {
        let fields: Vec<_> = row.split_ascii_whitespace().collect();
        if let [_, interface, "inet", address, ..] = fields.as_slice()
            && address.split_once('/').is_some_and(|(ip, _)| ip == node)
        {
            return Ok((*interface).to_owned());
        }
    }
    let route = Command::new("ip")
        .args(["-o", "route", "get", "1.1.1.1"])
        .output()?;
    let output = String::from_utf8(route.stdout)?;
    let words: Vec<_> = output.split_ascii_whitespace().collect();
    words
        .windows(2)
        .find(|pair| pair[0] == "dev")
        .map(|pair| pair[1].to_owned())
        .with_context(|| format!("keepalived: cannot detect interface for {node}"))
}

fn peers(variable: &str, default: &str) -> Result<Vec<Ipv4Addr>> {
    setting(variable, default)
        .split(|c: char| c == ',' || c.is_ascii_whitespace())
        .filter(|s| !s.is_empty())
        .map(|peer| {
            peer.parse()
                .with_context(|| format!("invalid IP in {variable}"))
        })
        .collect()
}

struct Instance<'a> {
    name: &'a str,
    health: &'a str,
    state_file: &'a str,
    vip: String,
    prefix: u8,
    priority: u8,
    router_id: u8,
    peers: Vec<Ipv4Addr>,
}

impl Instance<'_> {
    fn render(&self, node: Ipv4Addr, interface: &str) -> Result<String> {
        if self.vip.is_empty() {
            return Ok(String::new());
        }
        let max_prefix = if self.vip.parse::<Ipv4Addr>().is_ok() {
            32
        } else {
            self.vip
                .parse::<Ipv6Addr>()
                .context("invalid keepalived VIP")?;
            128
        };
        ensure!(
            self.prefix <= max_prefix && self.router_id > 0 && self.priority > 0,
            "invalid keepalived instance options"
        );
        let health = self.health;
        let name = self.name;
        let state = if self.peers.is_empty() {
            "MASTER"
        } else {
            "BACKUP"
        };
        let mut text = format!(
            "\nvrrp_script chk_{health} {{\n    script \"{BIN} keepalived-check {health}\"\n    interval 2\n    timeout 3\n    fall 3\n    rise 2\n    weight -30\n}}\n\nvrrp_instance {name} {{\n    state {state}\n    interface {interface}\n    virtual_router_id {}\n    priority {}\n    advert_int 1\n",
            self.router_id, self.priority
        );
        if !self.peers.is_empty() {
            text.push_str(&format!(
                "    preempt_delay 10\n    unicast_src_ip {node}\n    unicast_peer {{\n"
            ));
            for peer in &self.peers {
                text.push_str(&format!("        {peer}\n"));
            }
            text.push_str("    }\n");
        }
        text.push_str(&format!("    virtual_ipaddress {{\n        {}/{} dev {interface}\n    }}\n    track_script {{\n        chk_{health}\n    }}\n", self.vip,self.prefix));
        for (hook, state) in [
            ("master", "MASTER"),
            ("backup", "BACKUP"),
            ("fault", "FAULT"),
            ("stop", "STOP"),
        ] {
            text.push_str(&format!(
                "    notify_{hook} \"{BIN} keepalived-notify {state} {}\"\n",
                self.state_file
            ));
        }
        text.push_str("    garp_master_delay 1\n    garp_master_repeat 3\n}\n");
        Ok(text)
    }
}

pub fn start() -> Result<()> {
    let node: Ipv4Addr = setting("KEEPALIVED_NODE_IP", "")
        .parse()
        .context("KEEPALIVED_NODE_IP required")?;
    let interface = interface_for(node)?;
    ensure!(
        !interface.is_empty()
            && interface
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"_.:-".contains(&byte)),
        "invalid keepalived interface"
    );
    let fallback = setting("KEEPALIVED_PEERS", "");
    let file = Instance {
        name: "VOS_FILE_GATEWAY",
        health: "gateway",
        state_file: "state",
        vip: setting("KEEPALIVED_VIP", ""),
        prefix: setting("KEEPALIVED_VIP_PREFIX", "24").parse()?,
        priority: setting("KEEPALIVED_PRIORITY", "100").parse()?,
        router_id: setting("KEEPALIVED_VRRP_ID", "51").parse()?,
        peers: peers("KEEPALIVED_PEERS", "")?,
    };
    let rgw = Instance {
        name: "VOS_RGW_GATEWAY",
        health: "rgw",
        state_file: "state-VOS_RGW_GATEWAY",
        vip: setting("KEEPALIVED_RGW_VIP", ""),
        prefix: setting("KEEPALIVED_RGW_VIP_PREFIX", "24").parse()?,
        priority: setting("KEEPALIVED_RGW_PRIORITY", "100").parse()?,
        router_id: setting("KEEPALIVED_RGW_VRRP_ID", "52").parse()?,
        peers: peers("KEEPALIVED_RGW_PEERS", &fallback)?,
    };
    let mut config = format!(
        "global_defs {{\n    router_id KEEPALIVED_{}\n    enable_script_security\n    script_user root\n}}\n",
        node.to_string().replace('.', "-")
    );
    config.push_str(&file.render(node, &interface)?);
    config.push_str(&rgw.render(node, &interface)?);
    fs::create_dir_all("/etc/keepalived")?;
    fs::create_dir_all(DATA)?;
    fs::write(CONFIG, config)?;
    ensure!(
        Command::new("keepalived")
            .args(["-t", "-f", CONFIG])
            .status()?
            .success(),
        "invalid keepalived configuration"
    );
    Err(Command::new("keepalived")
        .args(["-n", "-l", "-f", CONFIG])
        .exec()
        .into())
}

pub async fn check(kind: &str) -> Result<()> {
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(2))
        .build()?;
    match kind {
        "gateway" => {
            let base = setting(
                "KEEPALIVED_HEALTH_URL_BASE",
                "http://127.0.0.1:19906/app/com.ictrek.vos-cluster-manager",
            );
            for service in setting("KEEPALIVED_SERVICES", "smb")
                .split(|c: char| c == ',' || c.is_ascii_whitespace())
                .filter(|s| !s.is_empty())
            {
                let response = client
                    .get(format!("{base}/api/gateway/health"))
                    .query(&[("service", service)])
                    .send()
                    .await?;
                ensure!(
                    !response.status().is_client_error() && !response.status().is_server_error(),
                    "gateway health check failed"
                );
            }
        }
        "rgw" => {
            let response = client
                .get(setting(
                    "KEEPALIVED_RGW_HEALTH_URL",
                    "http://127.0.0.1:7480/",
                ))
                .send()
                .await?;
            ensure!(
                matches!(response.status().as_u16(), 200 | 403),
                "RGW health check failed"
            );
        }
        _ => bail!("invalid keepalived health check"),
    }
    Ok(())
}

pub fn notify(state: &str, file: &str) -> Result<()> {
    ensure!(
        matches!(state, "MASTER" | "BACKUP" | "FAULT" | "STOP"),
        "invalid VRRP state"
    );
    ensure!(
        matches!(file, "state" | "state-VOS_RGW_GATEWAY"),
        "invalid VRRP instance"
    );
    fs::create_dir_all(DATA)?;
    let file = Path::new(DATA).join(file);
    let temp = file.with_extension(format!("tmp.{}", std::process::id()));
    fs::write(&temp, format!("{state}\n"))?;
    if let Err(error) = fs::rename(&temp, file) {
        let _ = fs::remove_file(temp);
        return Err(error.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_preserves_distinct_vips_and_unicast_election() {
        let mut instance = Instance {
            name: "VOS_RGW_GATEWAY",
            health: "rgw",
            state_file: "state-VOS_RGW_GATEWAY",
            vip: "10.1.2.100".into(),
            prefix: 24,
            priority: 100,
            router_id: 52,
            peers: Vec::new(),
        };
        let node = "10.1.2.5".parse().unwrap();
        let single = instance.render(node, "eth0").unwrap();
        assert!(single.contains("state MASTER"));
        assert!(single.contains("notify_master \"/usr/local/bin/v-scheduler keepalived-notify MASTER state-VOS_RGW_GATEWAY\""));
        assert!(!single.contains("unicast_peer"));
        instance.peers.push("10.1.2.6".parse().unwrap());
        let cluster = instance.render(node, "eth0").unwrap();
        assert!(cluster.contains("state BACKUP"));
        assert!(cluster.contains("unicast_peer {\n        10.1.2.6\n"));
        assert!(cluster.contains("10.1.2.100/24 dev eth0"));
    }
}
