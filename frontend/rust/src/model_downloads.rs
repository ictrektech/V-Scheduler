use crate::{encode_path_segment, escape_markup, field};
use serde_json::{Value, json};
use std::{collections::BTreeSet, fmt::Write};

const PULL: &str = "/api/v1/models/pull";
const TASKS: &str = "/api/v1/tasks";
const IMPORT: &str = "/api/v1/models/import-archive";
const PARTIAL: &str = "READY 仅表示所选范围完成";
const KEEP_FILES: &str = "追加到已有模型（保留已下载文件）";
const ARCHIVES: &str =
    "支持 zip / tar / tar.gz / tar.bz2 / tar.xz / tgz，解压成功后才切换当前版本。";
const BAD_ID: &str = "请输入模型名称";
const BAD_SELECTION: &str = "请选择要下载的文件";
const BAD_ARCHIVE: &str = "请选择压缩包";
const DELETE_NOTICE: &str = "确认删除任务记录（不会删除模型）";
const LABELS: &[&str] = &[
    "拉取新模型",
    "平台",
    "模型名称",
    "显示名称",
    "下载完整仓库",
    "选择文件下载",
    KEEP_FILES,
    "读取仓库文件",
    "搜索文件",
    "选择搜索结果",
    "清空选择",
    "已下载",
    PARTIAL,
    "开始下载",
    "压缩包导入",
    "压缩包",
    "模型 ID",
    "远端仓库（可选）",
    "版本",
    ARCHIVES,
    "替换已有模型",
    "导入中…",
    "导入模型",
    "刷新",
    "清理临时文件",
    "PENDING",
    "DOWNLOADING",
    "VERIFYING",
    "READY",
    "FAILED",
    "个文件",
    "追加文件",
    "取消",
    "重试",
    "删除记录",
    "复制任务 ID",
    "暂无下载任务",
    BAD_ID,
    BAD_SELECTION,
    BAD_ARCHIVE,
    DELETE_NOTICE,
    "下载任务已创建: ",
    "导入成功",
    "清理完成",
    "已复制",
    "复制失败",
];

fn values(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn size(value: Option<f64>) -> String {
    let Some(mut value) = value else {
        return "—".into();
    };
    for (index, unit) in ["B", "KiB", "MiB", "GiB", "TiB"].into_iter().enumerate() {
        if value < 1024.0 || unit == "TiB" {
            return format!("{:.*} {unit}", usize::from(index != 0), value);
        }
        value /= 1024.0;
    }
    unreachable!()
}

fn invalidate(state: &mut Value) {
    state["revision"] = json!(state["revision"].as_u64().unwrap_or_default() + 1);
    state["listing"] = Value::Null;
    state["selected"] = json!([]);
}

fn effect(state: &mut Value, effects: &mut Vec<Value>, request: Value) {
    state["error"] = Value::Null;
    state["busy"] = json!(true);
    effects.push(request);
}

fn request(
    state: &mut Value,
    effects: &mut Vec<Value>,
    path: &str,
    method: &str,
    body: Option<Value>,
    event: Value,
) {
    let mut reply = json!({"kind":"request","path":path,"method":method,"event":event});
    if let Some(body) = body {
        reply["body"] = body;
    }
    effect(state, effects, reply);
}

fn tasks(state: &mut Value, effects: &mut Vec<Value>) {
    request(
        state,
        effects,
        TASKS,
        "GET",
        None,
        json!({"type":"tasks_loaded"}),
    );
}

fn visible_files(state: &Value) -> Vec<&Value> {
    let query = field(&state["file_query"]).to_lowercase();
    values(&state["listing"]["files"])
        .iter()
        .filter(|entry| field(&entry["path"]).to_lowercase().contains(&query))
        .collect()
}

fn choose(state: &mut Value, which: &str, event: &Value) {
    let mut selected: Vec<Value> = values(&state["selected"]).to_vec();
    match which {
        "select_visible" => {
            let mut known: BTreeSet<String> = selected
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect();
            for entry in visible_files(state) {
                let path = field(&entry["path"]);
                if entry["downloaded"] != true && known.insert(path.into()) {
                    selected.push(json!(path));
                }
            }
        }
        "clear_selection" => selected.clear(),
        "file" => {
            let path = field(&event["value"]);
            if values(&state["listing"]["files"]).iter().any(|entry| {
                entry["path"] == path && (entry["downloaded"] != true || state["append"] != true)
            }) {
                if let Some(position) = selected.iter().position(|selected| selected == path) {
                    selected.remove(position);
                } else {
                    selected.push(json!(path));
                }
            }
        }
        _ => {}
    }
    state["selected"] = json!(selected);
}

fn submit_pull(state: &mut Value, effects: &mut Vec<Value>) {
    let id = field(&state["model_id"]).trim();
    if id.is_empty() {
        state["error_key"] = json!(BAD_ID);
        return;
    }
    let source = field(&state["source"]);
    let selected = source != "ollama" && state["scope"] == "selected";
    if selected && values(&state["selected"]).is_empty() {
        state["error_key"] = json!(BAD_SELECTION);
        return;
    }
    let rest = ["ollama://", "hf://", "ms://"]
        .into_iter()
        .find_map(|prefix| id.strip_prefix(prefix))
        .unwrap_or(id);
    let name = state["display_name"]
        .as_str()
        .filter(|name| !name.is_empty());
    let mut body = json!({"source":source,"model_id":format!("{source}://{rest}"),"name":name});
    if selected {
        body["files"] = state["selected"].clone();
        body["append"] = json!(state["append"] == true);
    }
    request(
        state,
        effects,
        PULL,
        "POST",
        Some(body),
        json!({"type":"pulled"}),
    );
}

fn submit_archive(state: &mut Value, effects: &mut Vec<Value>) {
    if state["archive_file"]["name"].is_null() {
        state["error_key"] = json!(BAD_ARCHIVE);
        return;
    }
    let fields = json!({"source":field(&state["import_source"]),"model_id":field(&state["import_id"]),
        "remote_repo":field(&state["remote_repo"]),"name":field(&state["import_name"]),
        "version":field(&state["import_version"]),"replace_existing":(state["replace_existing"]==true).to_string()});
    effect(
        state,
        effects,
        json!({"kind":"upload","path":IMPORT,"slot":"model-archive","field":"archive","fields":fields,
        "event":{"type":"imported"}}),
    );
}

fn task_action(state: &mut Value, effects: &mut Vec<Value>, which: &str, id: &str, labels: &Value) {
    let task = values(&state["tasks"])
        .iter()
        .find(|task| task["task_id"] == id);
    let Some(task) = task else {
        return;
    };
    if which == "delete_task" {
        effects.push(
            json!({"kind":"confirm","text":labels[DELETE_NOTICE].as_str().unwrap_or(DELETE_NOTICE),
            "event":{"type":"delete_confirmed","task":id}}),
        );
    } else {
        let phase = field(&task["phase"]);
        let action = match which {
            "cancel_task" if !matches!(phase, "READY" | "FAILED") => "cancel",
            "retry_task" if phase == "FAILED" => "retry",
            _ => return,
        };
        request(
            state,
            effects,
            &format!("{TASKS}/{}/{action}", encode_path_segment(id)),
            "POST",
            Some(json!({})),
            json!({"type":"task_changed"}),
        );
    }
}

pub(crate) fn update(bytes: &[u8]) -> Value {
    let Ok(input) = serde_json::from_slice::<Value>(bytes) else {
        return Value::Null;
    };
    let event = &input["event"];
    let kind = field(&event["type"]);
    if kind == "labels" {
        return json!(LABELS);
    }
    let mut state = input["state"].clone();
    if state.is_null() {
        state = json!({"source":"ollama","scope":"full","import_source":"hf","selected":[]});
    }
    let context = &input["context"];
    let tab = field(&context["tab"]);
    let labels = &input["labels"];
    let mut effects = Vec::new();
    if context["draft"]["generation"].is_u64()
        && context["draft"]["generation"] != state["draft_version"]
    {
        let draft = &context["draft"];
        state["draft_version"] = draft["generation"].clone();
        for field in ["source", "model_id", "display_name"] {
            state[field] = draft[field].clone();
        }
        state["scope"] = json!("selected");
        state["append"] = json!(true);
        invalidate(&mut state);
    }
    if state["tab"] != tab {
        state["tab"] = json!(tab);
        state["error"] = Value::Null;
        state["error_key"] = Value::Null;
        if tab == "tasks" && state["busy"] != true {
            tasks(&mut state, &mut effects);
        }
    }
    handle(kind, event, tab, labels, &mut state, &mut effects);
    let html = match tab {
        "pull" => render_pull(&state, labels),
        "import" => render_archive(&state, labels),
        "tasks" => render_tasks(&state, labels),
        _ => String::new(),
    };
    json!({"state":state,"effects":effects,"html":html})
}

fn handle(
    kind: &str,
    event: &Value,
    tab: &str,
    labels: &Value,
    state: &mut Value,
    effects: &mut Vec<Value>,
) {
    let busy = state["busy"] == true;
    match kind {
        "source" | "model_id" => {
            if state[kind] != event["value"] {
                state[kind] = event["value"].clone();
                invalidate(state);
            }
        }
        "preset" => {
            state["source"] = json!("ollama");
            state["model_id"] = event["value"].clone();
            invalidate(state);
        }
        "display_name" | "scope" | "append" | "file_query" | "import_source" | "archive_file"
        | "import_id" | "remote_repo" | "import_name" | "import_version" | "replace_existing" => {
            state[kind] = event["value"].clone()
        }
        "file" | "select_visible" | "clear_selection" => choose(state, kind, event),
        "read_files" if !busy => {
            let source = field(&state["source"]);
            let id = field(&state["model_id"]).trim();
            if matches!(source, "hf" | "ms") && !id.is_empty() {
                let path = format!(
                    "/api/v1/models/repository-files?source={source}&model_id={}",
                    encode_path_segment(id)
                );
                let revision = state["revision"].clone();
                state["error_key"] = Value::Null;
                request(
                    state,
                    effects,
                    &path,
                    "GET",
                    None,
                    json!({"type":"files_loaded","revision":revision}),
                );
            }
        }
        "files_loaded" => {
            state["busy"] = json!(false);
            if event["revision"] == state["revision"] {
                if event["ok"] == true {
                    state["listing"] = event["value"].clone();
                    state["selected"] = json!([]);
                } else {
                    state["error"] = event["message"].clone();
                }
            }
        }
        "pull" | "import" if !busy => {
            state["error_key"] = Value::Null;
            state["error"] = Value::Null;
            if kind == "pull" {
                submit_pull(state, effects);
            } else {
                submit_archive(state, effects);
            }
        }
        "pulled" | "imported" => {
            state["busy"] = json!(false);
            if event["ok"] == true {
                let (tab, notice, value) = if kind == "pulled" {
                    (
                        "tasks",
                        "下载任务已创建: ",
                        event["value"]["task_id"].clone(),
                    )
                } else {
                    ("models", "导入成功", Value::Null)
                };
                if kind == "imported" {
                    state["archive_file"] = Value::Null;
                    effects.push(json!({"kind":"clear_file","slot":"model-archive"}));
                }
                effects.push(json!({"kind":"notify","name":"complete","value":{"tab":tab,"notice":notice,"value":value}}));
            } else {
                state["error"] = event["message"].clone();
            }
        }
        "poll" | "refresh" if tab == "tasks" && !busy => {
            if kind == "poll" {
                state["busy"] = json!(true);
                effects.push(json!({"kind":"request","path":TASKS,"event":{"type":"tasks_loaded","quiet":true}}));
            } else {
                tasks(state, effects);
            }
        }
        "tasks_loaded" => {
            state["busy"] = json!(false);
            if event["ok"] == true {
                state["tasks"] = event["value"].clone();
            } else if event["quiet"] != true {
                state["error"] = event["message"].clone();
            }
        }
        "cancel_task" | "retry_task" | "delete_task" if !busy => {
            task_action(state, effects, kind, field(&event["value"]), labels)
        }
        "delete_confirmed" if event["ok"] == true && !busy => {
            let id = encode_path_segment(field(&event["task"]));
            request(
                state,
                effects,
                &format!("{TASKS}/{id}"),
                "DELETE",
                None,
                json!({"type":"task_changed"}),
            );
        }
        "task_changed" => {
            state["busy"] = json!(false);
            if event["ok"] == true {
                if tab == "tasks" {
                    tasks(state, effects);
                }
            } else {
                state["error"] = event["message"].clone();
            }
        }
        "cleanup" if !busy => {
            request(
                state,
                effects,
                "/api/v1/models/cleanup",
                "POST",
                Some(json!({})),
                json!({"type":"cleaned"}),
            );
        }
        "cleaned" => {
            state["busy"] = json!(false);
            if event["ok"] == true {
                effects.push(
                    json!({"kind":"notify","name":"notice","value":{"notice":"清理完成",
                    "value":format!(" · {}",size(event["value"]["freed_bytes"].as_f64()))}}),
                );
            } else {
                state["error"] = event["message"].clone();
            }
        }
        "copy_task" => {
            let id = field(&event["value"]);
            effects.push(json!({"kind":"copy","text":id,"event":{"type":"copied"}}));
        }
        "copied" if event["ok"] == true => {
            effects.push(json!({"kind":"notify","name":"notice","value":{"notice":"已复制"}}))
        }
        "copied" => state["error_key"] = json!("复制失败"),
        _ => {}
    }
}

fn labels(input: &Value) -> impl Fn(&str) -> String + '_ {
    |key| escape_markup(input[key].as_str().unwrap_or(key))
}

fn show_error(html: &mut String, state: &Value, label: impl Fn(&str) -> String) {
    let error = if let Some(key) = state["error_key"].as_str() {
        label(key)
    } else {
        escape_markup(field(&state["error"]))
    };
    if !error.is_empty() {
        write!(html, r#"<p role="alert" class="error">{error}</p>"#).unwrap();
    }
}

fn disabled(is_disabled: bool) -> &'static str {
    if is_disabled { " disabled" } else { "" }
}
fn checked(is_checked: bool) -> &'static str {
    if is_checked { " checked" } else { "" }
}

fn sources(html: &mut String, state: &Value, key: &str, allow_ollama: bool) {
    write!(html, r#"<select data-action="{key}" data-focus="{key}">"#).unwrap();
    for (id, title) in [
        ("ollama", "Ollama"),
        ("hf", "HuggingFace"),
        ("ms", "ModelScope"),
    ] {
        if id == "ollama" && !allow_ollama {
            continue;
        }
        let selected = if state[key] == id { " selected" } else { "" };
        write!(html, r#"<option value="{id}"{selected}>{title}</option>"#).unwrap();
    }
    html.push_str("</select>");
}

fn render_pull(state: &Value, translation: &Value) -> String {
    let label = labels(translation);
    let ollama = state["source"] == "ollama";
    let selected_scope = state["scope"] == "selected";
    let model = field(&state["model_id"]);
    let busy = state["busy"] == true;
    let mut html = format!(
        r#"<section class="panel hub-card"><h2>{}</h2>"#,
        label("拉取新模型")
    );
    show_error(&mut html, state, &label);
    write!(
        html,
        r#"<form data-submit="pull"><div class="hub-form"><label>{}"#,
        label("平台")
    )
    .unwrap();
    sources(&mut html, state, "source", true);
    write!(html,r#"</label><label>{}<input data-action="model_id" data-event="input" data-focus="model_id" required placeholder="{}" value="{}"></label><label>{}<input data-action="display_name" data-event="input" data-focus="display_name" value="{}"></label></div>"#,
        label("模型名称"),if ollama{"qwen3.5:2b"}else{"org/repo"},escape_markup(model),
        label("显示名称"),escape_markup(field(&state["display_name"]))).unwrap();
    if !ollama {
        write!(html,r#"<div class="hub-scope"><label><input name="download-scope" data-action="scope" data-focus="scope-full" type="radio" value="full"{}>{}</label><label><input name="download-scope" data-action="scope" data-focus="scope-selected" type="radio" value="selected"{}>{}</label>"#,
            checked(!selected_scope),label("下载完整仓库"),checked(selected_scope),label("选择文件下载")).unwrap();
        if selected_scope {
            write!(html,r#"<label><input type="checkbox" data-action="append" data-focus="append"{}>{}</label>"#,
                checked(state["append"]==true),label(KEEP_FILES)).unwrap();
        }
        write!(html,r#"<button type="button" data-action="read_files" data-focus="read-files"{}>{}</button></div>"#,
            disabled(busy||model.trim().is_empty()),label("读取仓库文件")).unwrap();
    }
    if !ollama && !state["listing"].is_null() {
        let selected = values(&state["selected"]);
        let bytes = values(&state["listing"]["files"])
            .iter()
            .filter(|file| selected.contains(&file["path"]))
            .filter_map(|file| file["size"].as_f64())
            .sum::<f64>();
        write!(html,r#"<div class="hub-toolbar"><input data-action="file_query" data-event="input" data-focus="file_query" placeholder="{}" value="{}"><button type="button" data-action="select_visible">{}</button><button type="button" data-action="clear_selection">{}</button><span>{} · {}</span></div><div class="hub-file-list" data-scroll="repository-files">"#,
            label("搜索文件"),escape_markup(field(&state["file_query"])),label("选择搜索结果"),label("清空选择"),
            selected.len(),size(Some(bytes))).unwrap();
        for file in visible_files(state) {
            let path = escape_markup(field(&file["path"]));
            html.push_str("<label>");
            if selected_scope {
                write!(html,r#"<input type="checkbox" data-action="file" data-value="{path}" data-focus="file:{path}"{}{}>"#,
                    checked(selected.contains(&file["path"])),disabled(file["downloaded"]==true&&state["append"]==true)).unwrap();
            }
            write!(
                html,
                "<code>{path}</code><span>{}</span>",
                size(file["size"].as_f64())
            )
            .unwrap();
            if file["downloaded"] == true {
                write!(html, "<small>{}</small>", label("已下载")).unwrap();
            }
            html.push_str("</label>");
        }
        html.push_str("</div>");
    }
    write!(html,r#"<p>{}</p><button class="primary" type="submit"{}>{}</button></form><div class="hub-actions">"#,
        label(PARTIAL),disabled(busy),label("开始下载")).unwrap();
    for model in ["qwen3.5:2b", "bge-m3", "qllama/bge-reranker-v2-m3:q8_0"] {
        write!(
            html,
            r#"<button type="button" data-action="preset" data-value="{model}">{model}</button>"#
        )
        .unwrap();
    }
    html.push_str("</div></section>");
    html
}

fn render_archive(state: &Value, translation: &Value) -> String {
    let label = labels(translation);
    let busy = state["busy"] == true;
    let mut html = format!(
        r#"<section class="panel hub-card"><h2>{}</h2>"#,
        label("压缩包导入")
    );
    show_error(&mut html, state, &label);
    write!(
        html,
        r#"<form data-submit="import"><div class="hub-form"><label>{}"#,
        label("平台")
    )
    .unwrap();
    sources(&mut html, state, "import_source", false);
    write!(html,r#"</label><label>{}<input type="file" accept=".zip,.tar,.gz,.tgz,.bz2,.tbz2,.xz,.txz" data-file="model-archive" data-action="archive_file" data-focus="archive_file" required></label>"#,
        label("压缩包")).unwrap();
    for (key, title, placeholder) in [
        ("import_id", "模型 ID", "local/my-model"),
        ("remote_repo", "远端仓库（可选）", "org/repo"),
        ("import_name", "显示名称", ""),
        ("import_version", "版本", ""),
    ] {
        write!(html,r#"<label>{}<input data-action="{key}" data-event="input" data-focus="{key}" placeholder="{placeholder}" value="{}"></label>"#,
            label(title),escape_markup(field(&state[key]))).unwrap();
    }
    write!(html,r#"</div><p>{}</p><label class="hub-check"><input type="checkbox" data-action="replace_existing" data-focus="replace_existing"{}>{}</label><button class="primary" type="submit"{}>{}</button></form></section>"#,
        label(ARCHIVES),checked(state["replace_existing"]==true),label("替换已有模型"),disabled(busy),
        label(if busy{"导入中…"}else{"导入模型"})).unwrap();
    html
}

fn render_tasks(state: &Value, translation: &Value) -> String {
    let label = labels(translation);
    let disabled = disabled(state["busy"] == true);
    let mut html = String::new();
    show_error(&mut html, state, &label);
    write!(html,r#"<section class="hub-toolbar"><button type="button" data-action="refresh"{disabled}>{}</button><button type="button" data-action="cleanup"{disabled}>{}</button></section>"#,
        label("刷新"),label("清理临时文件")).unwrap();
    let tasks = values(&state["tasks"]);
    for task in tasks {
        let id = escape_markup(field(&task["task_id"]));
        let phase = field(&task["phase"]);
        let progress = task["progress"].as_f64().unwrap_or_default();
        let model = escape_markup(field(&task["model_id"]));
        let mut summary = format!("{:.1}%", progress * 100.0);
        if !matches!(phase, "READY" | "FAILED" | "CANCELLED" | "CANCELED") && progress < 1.0 {
            if let Some(speed) = task["speed"].as_f64().filter(|v| *v > 0.0) {
                write!(summary, " · {}/s", size(Some(speed))).unwrap();
            }
            if let Some(eta) = task["eta"].as_f64().filter(|v| *v > 0.0) {
                write!(summary, " · ETA {:.0}s", eta.ceil()).unwrap();
            }
        }
        write!(html,r#"<article class="panel hub-card"><div class="hub-card-title"><h3>{model}</h3><span class="hub-state {}">{}</span></div><progress aria-label="{model}" value="{progress}" max="1"></progress><p>{summary}</p><code>{id}</code>"#,
            escape_markup(&phase.to_lowercase()),label(phase)).unwrap();
        if let Some(files) = task["files"].as_array() {
            write!(
                html,
                "<p>{} {} · {}</p>",
                files.len(),
                label("个文件"),
                label(if task["append"] == true {
                    "追加文件"
                } else {
                    "选择文件下载"
                })
            )
            .unwrap();
        }
        if let Some(error) = task["error_msg"].as_str().filter(|error| !error.is_empty()) {
            write!(html, r#"<p class="error">{}</p>"#, escape_markup(error)).unwrap();
        }
        html.push_str(r#"<div class="hub-actions">"#);
        for (action, title, visible) in [
            ("cancel_task", "取消", !matches!(phase, "READY" | "FAILED")),
            ("retry_task", "重试", phase == "FAILED"),
            ("delete_task", "删除记录", true),
            ("copy_task", "复制任务 ID", true),
        ] {
            if !visible {
                continue;
            }
            let disabled = if action == "copy_task" { "" } else { disabled };
            write!(html,r#"<button type="button" data-action="{action}" data-value="{id}" data-focus="{action}:{id}"{disabled}>{}</button>"#,label(title)).unwrap();
        }
        html.push_str("</div></article>");
    }
    if tasks.is_empty() {
        write!(
            html,
            r#"<p class="panel hub-empty">{}</p>"#,
            label("暂无下载任务")
        )
        .unwrap();
    }
    html
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn show_only_available_transfer_rates_and_estimates() {
        let mut state = json!({"tasks":[{"phase":"READY","model_id":"org/a","progress":1.0,"eta":42,"speed":2048}]});
        let done = render_tasks(&state, &Value::Null);
        assert!(done.contains("100.0%</p>"));
        state["tasks"][0]["phase"] = json!("DOWNLOADING");
        state["tasks"][0]["progress"] = json!(0.25);
        let active = render_tasks(&state, &Value::Null);
        assert!(active.contains("25.0% · 2.0 KiB/s · ETA 42s"));
        state["tasks"][0]["eta"] = Value::Null;
        state["tasks"][0]["speed"] = Value::Null;
        assert!(render_tasks(&state, &Value::Null).contains("25.0%</p>"));
    }

    #[test]
    fn ignores_obsolete_repository_listing_and_submits_exact_appended_files() {
        let run = |state: Value, event: Value| {
            update(
                json!({"state":state,"event":event,
            "context":{"tab":"pull"}})
                .to_string()
                .as_bytes(),
            )
        };
        let opened = run(Value::Null, json!({"type":"source","value":"hf"}));
        let old = run(
            opened["state"].clone(),
            json!({"type":"model_id","value":"org/old"}),
        );
        let requested = run(old["state"].clone(), json!({"type":"read_files"}));
        let obsolete = requested["effects"][0]["event"]["revision"].clone();
        let changed = run(
            requested["state"].clone(),
            json!({"type":"model_id","value":"org/new"}),
        );
        let stale = run(
            changed["state"].clone(),
            json!({"type":"files_loaded","ok":true,"revision":obsolete,
            "value":{"files":[{"path":"obsolete.gguf"}]}}),
        );
        assert!(stale["state"]["listing"].is_null());
        let mut state = stale["state"].clone();
        state["scope"] = json!("selected");
        state["append"] = json!(true);
        state["listing"] = json!({"files":[{"path":"existing.gguf","downloaded":true},
            {"path":"new.gguf","size":1048576}]});
        let selected = run(state, json!({"type":"select_visible"}));
        let pull = run(selected["state"].clone(), json!({"type":"pull"}));
        assert_eq!(
            pull["effects"][0]["body"],
            json!({"source":"hf","model_id":"hf://org/new",
            "name":null,"files":["new.gguf"],"append":true})
        );
        assert!(!field(&pull["html"]).contains("obsolete.gguf"));
    }
}
