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

impl Stage<'_> {
    async fn execute(
        &self,
        node: &DeployNode,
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
            let result = run_on_node(self.deps, node, self.script, self.timeout, live.sink()).await;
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
        let jobs = nodes.iter().map(|node| self.execute(node));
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
