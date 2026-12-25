//! One barrier per lifecycle stage. Only SSH operations within a stage overlap.
use std::time::Duration;

use super::activities::{run_on_node, stage_error, synthesized_output};
use super::{DeployDeps, DeployNode};
use crate::error::ModelinferError;
use crate::observability::{self, NodeRef, StageGlobal, kind};
use crate::time;

pub(super) struct Stage<'a> {
    pub deps: &'a DeployDeps,
    pub run_id: &'a str,
    pub deployment_id: &'a str,
    pub kind: &'a str,
    pub name: &'a str,
    pub script: &'a str,
    pub timeout: Duration,
}

fn common_links(reports: Vec<String>) -> String {
    let mut sets = reports.iter().map(|raw| {
        raw.trim().trim_start_matches('=').split(',')
            .filter(|name| !name.is_empty() && name.bytes().all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c)))
            .collect::<std::collections::BTreeSet<_>>()
    });
    let mut common = sets.next().unwrap_or_default();
    for set in sets {
        common.retain(|name| set.contains(name));
    }
    common.into_iter().collect::<Vec<_>>().join(",")
}

#[test]
fn links_require_every_rank() {
    let a = "=rocep1s0f1,roceP2p1s0f1";
    assert_eq!(common_links(vec![a.into(), "=roceP2p1s0f1".into(), a.into()]), "roceP2p1s0f1");
    let pair = "roceP2p1s0f1,rocep1s0f1";
    assert_eq!(common_links(vec![a.into(), pair.into()]), pair);
    assert_eq!(common_links(vec![a.into(), String::new()]), "");
    assert_eq!(common_links(vec!["=mlx5_1".into(), "=mlx5_10".into()]), "");
}

impl Stage<'_> {
    async fn execute(
        &self,
        node: &DeployNode,
        links: Option<&str>,
    ) -> (Vec<serde_json::Value>, Option<ModelinferError>) {
        let mut contributions = Vec::new();
        let node_ref = NodeRef::new(&node.id, &node.name, &node.host);
        let attempts = if self.kind == kind::START { 2 } else { 1 };
        for attempt in 1..=attempts {
            let started = time::now_iso();
            let empty = crate::ssh::SshOutput {
                exit_code: -1,
                stdout: String::new(),
                stderr: String::new(),
            };
            let live = observability::live::Attempt::start(&observability::script_req(
                self.run_id,
                self.deployment_id,
                self.kind,
                self.name,
                &node_ref,
                attempt,
                &empty,
                &started,
                "",
            ));
            let result = run_on_node(self.deps, node, self.script, links, self.timeout, live.sink()).await;
            let finished = time::now_iso();
            let (output, error) = match result {
                Ok(out) => {
                    let error = (out.exit_code != 0).then(|| stage_error(node, &out));
                    (out, error)
                }
                Err(e) => (synthesized_output(&e), Some(e)),
            };
            let record = observability::script_req(
                self.run_id,
                self.deployment_id,
                self.kind,
                self.name,
                &node_ref,
                attempt,
                &output,
                &started,
                &finished,
            );
            match observability::store::record_attempt(&self.deps.db, &record, live.id.clone())
                .await
            {
                Ok(value) => contributions.push(value),
                Err(e) => {
                    tracing::warn!(target: "modelinfer_deploy", error = %e.msg, "记录脚本执行失败（忽略）");
                }
            }
            if error.is_none() || attempt == attempts {
                return (contributions, error);
            }
        }
        unreachable!()
    }

    pub async fn run(
        &self,
        nodes: Vec<&DeployNode>,
        order: &str,
    ) -> (StageGlobal, Vec<ModelinferError>) {
        // Snapshot all ranks before starting even the first serial script.
        // For a single node the local env.sh probe already gives the intersection.
        let links = if nodes.len() > 1 {
            let probe = format!("{}\nprintf '%s' \"$MODELINFER_NODE_IB_HCA_LINK_UP\"", super::script::IB_HCA_LINK_UP_EXPORT);
            let reports = futures::future::join_all(nodes.iter().map(|node| async {
                match self.deps.ssh.run(&super::activities::target_of(node), &probe).await {
                    Ok(out) if out.exit_code == 0 => out.stdout,
                    _ => {
                        tracing::warn!(node = %node.id, "RDMA probe failed, clearing common HCA list");
                        String::new()
                    }
                }
            })).await;
            Some(common_links(reports))
        } else { None };
        let jobs = nodes.iter().map(|node| self.execute(node, links.as_deref()));
        let outcomes = if order == "parallel" {
            // join_all drains every sibling on failure and preserves rank order for merging.
            futures::future::join_all(jobs).await
        } else {
            let mut results = Vec::new();
            for job in jobs {
                let result = job.await;
                let abort = result.1.is_some() && self.kind == kind::START;
                results.push(result);
                if abort {
                    break;
                }
            }
            results
        };
        let mut global = StageGlobal::new();
        let mut errors = Vec::new();
        for (node, (part, error)) in nodes.into_iter().zip(outcomes) {
            for contribution in part {
                global.merge(&contribution);
            }
            if let Some(mut e) = error {
                e.msg = format!("{}@{}: {}", self.name, node.host, e.msg);
                errors.push(e);
            }
        }
        (global, errors)
    }
}
