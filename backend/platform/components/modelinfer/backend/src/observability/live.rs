//! In-flight attempts share the final log ID. The worker and API share this
//! process. Drop removes the preview on cancellation as well as completion.
use super::store::{RecordScriptReq, RunLogView};
use std::sync::{Arc, Mutex};

const TAIL: usize = 64 * 1024;
#[derive(Default)]
struct Buffer {
    bytes: i64,
    tail: std::collections::VecDeque<u8>,
}
impl Buffer {
    fn append(&mut self, bytes: &[u8]) {
        self.bytes += bytes.len() as i64;
        let bytes = &bytes[bytes.len().saturating_sub(TAIL)..];
        self.tail
            .drain(..(self.tail.len() + bytes.len()).saturating_sub(TAIL));
        self.tail.extend(bytes);
    }
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.tail.iter().copied().collect::<Vec<_>>()).into_owned()
    }
}
type Streams = Arc<Mutex<[Buffer; 2]>>;
struct Preview {
    deployment: String,
    row: RunLogView,
    streams: Streams,
}
static ACTIVE: Mutex<Vec<Preview>> = Mutex::new(Vec::new());

pub(crate) struct Attempt {
    pub id: String,
    streams: Streams,
}
impl Attempt {
    pub fn start(req: &RecordScriptReq<'_>) -> Self {
        let streams = Streams::default();
        let id = ulid::Ulid::new().to_string();
        let row = RunLogView {
            id: id.clone(),
            run_id: req.run_id.into(),
            kind: req.kind.into(),
            stage: req.stage.into(),
            node_id: req.node_id.into(),
            node_name: req.node_name.into(),
            node_host: req.node_host.into(),
            attempt: req.attempt,
            started_at: req.started_at.into(),
            finished_at: String::new(),
            exit_code: -1,
            stdout: String::new(),
            stderr: String::new(),
            stdout_bytes: 0,
            stderr_bytes: 0,
            truncated: false,
            running: true,
        };
        ACTIVE.lock().unwrap().push(Preview {
            deployment: req.deployment_id.into(),
            row,
            streams: streams.clone(),
        });
        Self { id, streams }
    }
    pub fn sink(&self) -> crate::ssh::OutputSink {
        let streams = self.streams.clone();
        Arc::new(move |err, chunk| streams.lock().unwrap()[err as usize].append(chunk))
    }
}
impl Drop for Attempt {
    fn drop(&mut self) {
        ACTIVE.lock().unwrap().retain(|p| p.row.id != self.id);
    }
}
pub(super) fn snapshot(
    deployment: &str,
    run: &str,
    stage: Option<&str>,
    node: Option<&str>,
) -> Vec<RunLogView> {
    ACTIVE
        .lock()
        .unwrap()
        .iter()
        .filter(|p| {
            p.deployment == deployment
                && p.row.run_id == run
                && stage.is_none_or(|s| s == p.row.stage)
                && node.is_none_or(|n| n == p.row.node_id)
        })
        .map(|p| {
            let mut row = p.row.clone();
            let streams = p.streams.lock().unwrap();
            row.stdout = streams[0].text();
            row.stderr = streams[1].text();
            row.stdout_bytes = streams[0].bytes;
            row.stderr_bytes = streams[1].bytes;
            row.truncated = streams.iter().any(|b| b.bytes > TAIL as i64);
            row
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        observability::{NodeRef, kind, script_req, store},
        ssh::SshOutput,
    };

    #[tokio::test]
    async fn preview_is_scoped_and_handed_off_to_the_final_row() {
        let db = crate::db::connect("sqlite::memory:").await.unwrap();
        let run = store::create_run(&db, "d", kind::START, "manual", "start", "")
            .await
            .unwrap();
        let node = NodeRef::new("node", "node", "localhost");
        let out = SshOutput {
            exit_code: 0,
            stdout: "finished".into(),
            stderr: String::new(),
        };
        let req = script_req(
            &run,
            "d",
            kind::START,
            "pre-start",
            &node,
            1,
            &out,
            "a",
            "b",
        );
        let live = Attempt::start(&req);
        let sink = live.sink();
        sink(false, &vec![b'x'; TAIL + 1]);
        sink(true, "warning".as_bytes());
        sink(false, b"ready");
        let query = || store::list_run_logs(&db, "d", &run, Some("pre-start"), Some("node"));
        let rows = query().await.unwrap();
        assert!(rows[0].running && rows[0].truncated);
        assert_eq!(rows[0].stdout.len(), TAIL);
        assert!(rows[0].stdout.ends_with("ready"));
        assert_eq!(rows[0].stderr, "warning");
        assert!(snapshot("other", &run, None, None).is_empty());
        assert!(snapshot("d", &run, None, Some("other")).is_empty());
        store::record_attempt(&db, &req, live.id.clone())
            .await
            .unwrap();
        let saved = query().await.unwrap();
        assert_eq!(saved.len(), 1);
        assert!(!saved[0].running);
        assert_eq!(saved[0].stdout, "finished");
        drop(live);
        assert!(snapshot("d", &run, None, None).is_empty());
    }
}
