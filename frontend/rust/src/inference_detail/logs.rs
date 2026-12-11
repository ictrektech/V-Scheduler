use super::{Labels, State, button};
use crate::{encode_path_segment as enc, escape_markup as esc, field};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fmt::Write;

const MAX_LOG_BYTES: usize = 512 * 1024;

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
pub(super) struct Log {
    container: String,
    node: String,
    revision: u64,
    buffer: String,
    pending: String,
    current: Vec<String>,
    running: bool,
    paused: bool,
    failed: bool,
}

impl Log {
    fn start(&mut self, base: &str, effects: &mut Vec<Value>) {
        self.revision += 1;
        self.running = true;
        self.paused = false;
        self.failed = false;
        self.pending.clear();
        self.current.clear();
        let node = enc(&self.node);
        let name = enc(&self.container);
        effects.push(json!({"kind":"stream","path":format!("{base}/nodes/{node}/containers/{name}/stream?tail=30"),
            "event":{"type":"container_chunk","revision":self.revision}}));
    }
    fn stop(&mut self, effects: &mut Vec<Value>) {
        self.revision += 1;
        self.running = false;
        effects.push(json!({"kind":"stop_stream","event":{"type":"stopped"}}));
    }
    fn append(&mut self, text: &str, done: bool) {
        self.pending.push_str(text);
        let end = if done {
            self.pending.len()
        } else {
            self.pending.rfind('\n').map_or(0, |end| end + 1)
        };
        let tail = self.pending.split_off(end);
        let lines = std::mem::replace(&mut self.pending, tail);
        for line in lines.split_terminator('\n') {
            let line = line.trim_end_matches('\r');
            if line.is_empty() {
                self.flush();
            } else if let Some(line) = line.strip_prefix("data:") {
                self.current
                    .push(line.strip_prefix(' ').unwrap_or(line).to_owned());
            }
        }
        if done {
            self.flush();
        }
    }
    fn flush(&mut self) {
        if self.current.is_empty() {
            return;
        }
        if !self.buffer.is_empty() {
            self.buffer.push('\n');
        }
        self.buffer.push_str(&self.current.join("\n"));
        self.current.clear();
        if self.buffer.len() > MAX_LOG_BYTES {
            let mut start = self.buffer.len() - MAX_LOG_BYTES;
            while !self.buffer.is_char_boundary(start) {
                start += 1;
            }
            self.buffer.drain(..start);
        }
    }
}

pub(super) fn handle(
    state: &mut State,
    event: &Value,
    base: &str,
    effects: &mut Vec<Value>,
) -> bool {
    let log = &mut state.log;
    match field(&event["type"]){
        "container_logs"=>{
            let id=field(&event["value"]);
            if let Some(container)=state.containers.iter().find(|container|container["id"]==id){
                log.container=field(&container["name"]).to_owned();
                log.node=field(&container["node_id"]).to_owned();
                if log.container.is_empty() || log.node.is_empty(){return true}
                log.buffer.clear();
                state.modal="logs".into();
                log.start(base,effects);
            }
        }
        "container_chunk" if event["revision"].as_u64()==Some(log.revision)=>{
            if event["ok"]==true{
                log.append(field(&event["value"]),event["done"]==true);
            }else{log.failed=true;}
            if event["done"]==true{log.running=false;}
        }
        "container_chunk"=>{}
        "log_pause"=>{
            if log.running{log.stop(effects);log.paused=true;}
            else{log.start(base,effects);}
        }
        "log_clear"=>log.buffer.clear(),
        "log_download"=>effects.push(json!({"kind":"download","text":log.buffer,"filename":"container.log","mime":"text/plain;charset=utf-8","event":{"type":"downloaded"}})),
        "close" if state.modal=="logs"=>{
            log.stop(effects);
            state.modal.clear();
        }
        _=>return false,
    }
    true
}

pub(super) fn render(html: &mut String, state: &State, l: Labels) {
    let log = &state.log;
    let title = l("容器日志", "Container logs");
    write!(html,r#"<dialog class="inference-dialog" data-modal data-cancel="close" aria-label="{title}"><header><h3>{title} · {}</h3>"#,esc(&log.container)).unwrap();
    button(html, &l("关闭", "Close"), "close", "", false);
    html.push_str("</header><div class=\"deployment-actions\">");
    button(
        html,
        &if log.running {
            l("暂停", "Pause")
        } else if log.paused {
            l("继续", "Resume")
        } else {
            l("重连", "Reconnect")
        },
        "log_pause",
        "",
        false,
    );
    button(html, &l("清空", "Clear"), "log_clear", "", false);
    button(
        html,
        &l("下载日志", "Download logs"),
        "log_download",
        "",
        log.buffer.is_empty(),
    );
    html.push_str("</div>");
    if log.failed {
        write!(
            html,
            r#"<p class="error" role="alert">{}</p>"#,
            l(
                "日志连接中断，请重连",
                "Log stream disconnected. Reconnect to continue."
            )
        )
        .unwrap();
    }
    write!(
        html,
        r#"<pre data-scroll="inference-container-log">{}</pre></dialog>"#,
        esc(&log.buffer)
    )
    .unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sse_frames_and_multiline_payload_survive_chunk_boundaries() {
        let mut log = Log::default();
        log.append("event: log\r\ndata: fir", false);
        assert!(log.buffer.is_empty());
        log.append("st\r\ndata: second\r\n\r\ndata: third", false);
        assert_eq!(log.buffer, "first\nsecond");
        log.append("", true);
        assert_eq!(log.buffer, "first\nsecond\nthird");
    }
}
