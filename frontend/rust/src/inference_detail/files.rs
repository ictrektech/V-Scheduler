use super::{Labels, State, button, request, values};
use crate::{encode_path_segment as enc, escape_markup as esc, field};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fmt::Write;

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
pub(super) struct Files {
    list: Vec<Value>,
    selection: String,
    override_id: String,
    original: String,
    content: String,
    limit: usize,
    revision: u64,
    loading: bool,
}

fn refresh(base: &str, effects: &mut Vec<Value>) {
    effects.push(request(
        &format!("{base}/file-overrides"),
        "GET",
        None,
        json!({"type":"files_result"}),
    ));
}

pub(super) fn handle(
    state: &mut State,
    event: &Value,
    base: &str,
    effects: &mut Vec<Value>,
) -> bool {
    let files = &mut state.files;
    let value = &event["value"];
    let ok = event["ok"] == true;
    match field(&event["type"]) {
        "file_overrides" => {
            state.modal = "files".into();
            state.error.clear();
            *files = Files::default();
            refresh(base, effects);
        }
        "files_result" => {
            if ok {
                files.list = values(&value["files"]);
                files.limit = value["max_content_bytes"].as_u64().unwrap_or(65536) as usize;
            } else {
                state.failure(event);
            }
        }
        "file_open" if state.pending.is_empty() => {
            let path = field(value);
            let Some(file) = files.list.iter().find(|file| file["path"] == path) else {
                return true;
            };
            files.revision += 1;
            files.selection = path.into();
            files.override_id = field(&file["override_id"]).into();
            files.content.clear();
            files.original.clear();
            files.loading = true;
            let path = if files.override_id.is_empty() {
                format!("{base}/card-files/content?path={}", enc(path))
            } else {
                format!("{base}/file-overrides/{}", enc(&files.override_id))
            };
            effects.push(request(
                &path,
                "GET",
                None,
                json!({"type":"file_read","revision":files.revision}),
            ));
        }
        "file_read" if event["revision"].as_u64() == Some(files.revision) => {
            files.loading = false;
            if ok {
                files.content = field(&value["content"]).into();
                files.original = value["original_content"]
                    .as_str()
                    .unwrap_or(&files.content)
                    .into();
            } else {
                files.selection.clear();
                state.failure(event);
            }
        }
        "file_edit" if state.pending.is_empty() => files.content = field(value).into(),
        "file_reset" if state.pending.is_empty() => files.content = files.original.clone(),
        "file_save"
            if !files.selection.is_empty() && !files.loading && state.pending.is_empty() =>
        {
            if files.content.len() > files.limit {
                state.error = "file_limit".into();
                return true;
            }
            let (path, method, body) = if files.override_id.is_empty() {
                (
                    format!("{base}/file-overrides"),
                    "POST",
                    json!({"path":files.selection,"content":files.content}),
                )
            } else {
                (
                    format!("{base}/file-overrides/{}", enc(&files.override_id)),
                    "PUT",
                    json!({"content":files.content}),
                )
            };
            state.pending = "file".into();
            state.error.clear();
            effects.push(request(
                &path,
                method,
                Some(body),
                json!({"type":"file_saved"}),
            ));
        }
        "file_remove" if !files.override_id.is_empty() && state.pending.is_empty() => {
            let prompt = field(&event["action"]);
            effects.push(json!({"kind":"confirm","text":format!("{prompt} {}",files.selection),"event":{"type":"file_remove_confirmed"}}));
        }
        "file_remove_confirmed"
            if ok && !files.override_id.is_empty() && state.pending.is_empty() =>
        {
            state.pending = "file".into();
            effects.push(request(
                &format!("{base}/file-overrides/{}", enc(&files.override_id)),
                "DELETE",
                None,
                json!({"type":"file_saved","removed":true}),
            ));
        }
        "file_saved" => {
            state.pending.clear();
            if ok {
                if event["removed"] == true {
                    files.override_id.clear();
                    files.content = files.original.clone();
                } else {
                    files.override_id = field(&value["id"]).into();
                    files.content = field(&value["content"]).into();
                    files.original = field(&value["original_content"]).into();
                }
                refresh(base, effects);
            } else {
                state.failure(event);
            }
        }
        "file_open"
        | "file_read"
        | "file_edit"
        | "file_remove"
        | "file_save"
        | "file_reset"
        | "file_remove_confirmed" => {}
        _ => return false,
    }
    true
}

pub(super) fn render(html: &mut String, state: &State, l: Labels) {
    let title = l("部署文件覆盖", "Deployment file overrides");
    let files = &state.files;
    let busy = !state.pending.is_empty();
    write!(html,r#"<dialog class="inference-dialog" data-modal data-cancel="close" aria-label="{title}"><header><h3>{title}</h3>"#).unwrap();
    button(html, &l("关闭", "Close"), "close", "", busy);
    html.push_str("</header>");
    state.error_markup(html, l);
    html.push_str(r#"<ul class="deployment-actions">"#);
    for file in &files.list {
        let path = field(&file["path"]);
        html.push_str("<li>");
        button(html, &esc(path), "file_open", path, busy);
        if !field(&file["override_id"]).is_empty() {
            write!(html, " <small>{}</small>", l("已覆盖", "Overridden")).unwrap();
        }
        html.push_str("</li>");
    }
    html.push_str("</ul>");
    if files.loading {
        write!(html, "<p>{}</p>", l("正在读取文件…", "Loading file…")).unwrap();
    } else if !files.selection.is_empty() {
        let disabled = if busy { " disabled" } else { "" };
        let content_label = l("覆盖内容", "Override content");
        write!(html,r#"<h4>{}</h4><form data-submit="file_save"><label>{content_label}<textarea aria-label="{content_label}" rows="14" spellcheck="false" data-action="file_edit" data-event="input" data-focus="override-content"{disabled}>{}</textarea></label><button type="submit"{disabled}>{}</button></form>"#,
            esc(&files.selection),esc(&files.content),l("保存覆盖","Save override")).unwrap();
        button(
            html,
            &l("恢复编辑区原始内容", "Reset editor to original"),
            "file_reset",
            "",
            busy,
        );
        if !files.override_id.is_empty() {
            let disabled = if busy { " disabled" } else { "" };
            write!(html,r#"<button type="button" class="quiet" data-action="file_remove" data-operation="{}"{disabled}>{}</button>"#,
                l("删除此覆盖？","Delete this override?"),l("删除覆盖","Delete override")).unwrap();
        }
        write!(html,r#"<details data-disclosure="file-original"><summary>{}</summary><pre>{}</pre></details>"#,l("内容原文","Original content"),esc(&files.original)).unwrap();
    }
    html.push_str("</dialog>");
}
