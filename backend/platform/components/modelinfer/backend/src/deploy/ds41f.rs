//! Supply the ARM64 checkpoint tools on the node that performs conversion.
use super::{DeployRuntime, script::sh_quote};
use crate::error::{ModelinferError, codes};
use crate::ssh::{SshExec, SshTarget};
use std::path::Path;

const SUMS: &str = include_str!("ds41f.sha256");
const KEY: &str = "DS41F_TOOLS_DIR";

// Use the declared checkpoint, not the effective weight override. Other engines
// share this ID. Resolve only for this run and never rewrite saved settings.
pub(super) fn resolve(rt: &mut DeployRuntime) -> Option<String> {
    if rt.card_id != "com.ictrek.ds-v4.1-flash-gb10"
        || rt.card_weight_id != "deepseek-ai/DeepSeek-V4.1-Flash-1214"
        || rt.extra_env.contains_key(KEY)
        || !matches!(
            rt.configs.get(KEY).and_then(|v| v.as_str()),
            None | Some("" | "/opt/ds41f/bin")
        )
    {
        return None;
    }
    let dir = format!("{}/.modelinfer/ds41f-tools", rt.workdir);
    rt.configs.insert(KEY.into(), dir.clone().into());
    Some(dir)
}

pub(super) async fn ensure(
    ssh: &dyn SshExec,
    target: &SshTarget,
    dir: &str,
    source: &Path,
) -> Result<(), ModelinferError> {
    let failed = || {
        ModelinferError::new(
            codes::MODEL_DISTRIBUTION_FAILED,
            format!("节点 {} 的 DS41F 转换工具分发或校验失败", target.host),
        )
    };
    let root = sh_quote(dir);
    let check = format!(
        "test ! -L {root} && cd {root} && for f in dsw_convert dsw_verify dsw_load engram_pack; do test -f \"$f\" && test ! -L \"$f\" || exit 1; done && printf %s {} | sha256sum --status -c -",
        sh_quote(SUMS)
    );
    let finish = format!("{check} && chmod 755 -- dsw_convert dsw_verify dsw_load engram_pack");
    if ssh.run(target, &finish).await?.success() {
        return Ok(());
    }
    let mk = format!("test ! -L {root} && mkdir -p -- {root}");
    if !ssh.run(target, &mk).await?.success() {
        return Err(failed());
    }
    for line in SUMS.lines() {
        let (hash, name) = line.split_once("  ").ok_or_else(failed)?;
        let dest = format!("{dir}/{name}");
        let tmp = format!("{dest}.part");
        let temp = sh_quote(&tmp);
        if !ssh
            .run(target, &format!("rm -f -- {temp}"))
            .await?
            .success()
        {
            return Err(failed());
        }
        ssh.upload(target, &source.join(name), &tmp).await?;
        let install = format!(
            "printf '%s  %s\\n' {hash} {temp} | sha256sum --status -c - && mv -fT -- {temp} {}",
            sh_quote(&dest)
        );
        if !ssh.run(target, &install).await?.success() {
            return Err(failed());
        }
    }
    if !ssh.run(target, &finish).await?.success() {
        return Err(failed());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssh::{SshAuth, SshOutput};
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Sandbox(AtomicUsize);

    #[async_trait::async_trait]
    impl SshExec for Sandbox {
        async fn run(&self, _: &SshTarget, command: &str) -> Result<SshOutput, ModelinferError> {
            let out = std::process::Command::new("bash")
                .args(["-c", command])
                .output()
                .unwrap();
            Ok(SshOutput {
                exit_code: out.status.code().unwrap(),
                stdout: String::new(),
                stderr: String::from_utf8_lossy(&out.stderr).into(),
            })
        }
        async fn upload(
            &self,
            _: &SshTarget,
            local: &Path,
            remote: &str,
        ) -> Result<(), ModelinferError> {
            self.0.fetch_add(1, Ordering::Relaxed);
            std::fs::copy(local, remote).unwrap();
            Ok(())
        }
    }

    #[tokio::test]
    async fn distributes_verified_tools_and_reuses_or_repairs_cache() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("node dir");
        let source =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../../docker/ds41f-tools");
        let target = SshTarget {
            host: "local".into(),
            port: 0,
            user: String::new(),
            auth: SshAuth::Local,
            sudo_password: String::new(),
        };
        let ssh = Sandbox(AtomicUsize::new(0));
        for (i, count) in [4, 4, 8].into_iter().enumerate() {
            ensure(&ssh, &target, dir.to_str().unwrap(), &source)
                .await
                .unwrap();
            assert_eq!(ssh.0.load(Ordering::Relaxed), count);
            if i == 1 {
                std::fs::write(dir.join("dsw_load"), "broken").unwrap();
            }
        }
    }
}
