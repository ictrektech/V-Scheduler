use crate::{encode_path_segment, escape_markup, field};
use serde_json::{Value, json};
use std::fmt::Write;

const MODELS: &str = "/api/v1/models";
const BUDGET: &str = "scheduler:model-budgets";
const DIRECT_WARNING: &str = "直接放行会跳过调度准入：不检查节点剩余资源、不创建模型预算，请求直接发送到 Ollama。并发过高时可能与其他任务争抢资源，仅建议在受控场景使用。";
const CALIBRATION_WARNING: &str = "手动预算会覆盖调度器按模型体积和资源采样自动估算的数值。设置过低可能导致模型启动失败或与其他任务争抢资源；设置过高会长期占用 GPU 和内存，降低并发能力。请按实测结果调整，出现异常时恢复默认预算。";
const LIMIT_NOTE: &str = "运行上限约束客户端未提供或超界的上下文、线程、批量和输出 token；超过上限的请求会在调度准入前拒绝。";
const UNAVAILABLE: &str = "权重目录缺失、为空或链接无效。请恢复原目录和文件，再点击「同步磁盘」。";
const PARTIAL: &str = "READY 仅表示所选范围完成";
const RESOURCES: [(&str, &str); 4] = [
    ("cpu_millicores", "CPU 毫核"),
    ("memory_mib", "内存 MiB"),
    ("gpu_slots", "GPU 槽位"),
    ("gpu_memory_mib", "显存 MiB"),
];
const LIMITS: [(&str, &str); 6] = [
    ("max_tokens", "最大输出 token"),
    ("options.num_ctx", "上下文长度"),
    ("options.num_predict", "单次预测 token"),
    ("options.num_thread", "线程数"),
    ("options.num_batch", "批大小"),
    ("options.num_gpu", "GPU 层数上限"),
];
const LABELS: &[&str] = &[
    "本地模型",
    "搜索模型",
    "状态",
    "all",
    "ready",
    "pulling",
    "failed",
    "deleting",
    "同步磁盘",
    "检查全部更新",
    "拉取模型",
    "压缩包导入",
    "共享访问路径",
    "复制",
    "已选择文件",
    PARTIAL,
    UNAVAILABLE,
    "有可用更新",
    "已是最新版本",
    "模型预算",
    "调度器按预算为模型分配 CPU、内存和 GPU",
    "直接放行",
    "已校准",
    "自动估算",
    "跳过调度准入，请求直接发送到 Ollama",
    "上下文",
    "最大输出",
    "校准预算",
    "恢复默认",
    "查看文件",
    "导出权重",
    "追加文件",
    "检查更新",
    "更新模型",
    "查看接入状态",
    "删除",
    "暂无本地模型",
    "本地文件",
    "关闭",
    "确认删除模型",
    "恢复默认预算",
    "校准模型预算",
    DIRECT_WARNING,
    CALIBRATION_WARNING,
    "手动预算",
    "不做限制（直接放行）",
    "运行上限",
    LIMIT_NOTE,
    "我已了解风险，确认应用该设置",
    "保存中…",
    "保存校准",
    "取消",
    "CPU 和内存预算必须大于 0",
    "设置显存预算时必须设置 GPU 槽位",
    "运行上限必须是正数",
    "该模型已直接放行，不再参与调度准入",
    "模型预算已校准",
    "已恢复默认预算",
    "同步完成",
    "已复制",
    "复制失败",
];

fn rows(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn request(effects: &mut Vec<Value>, path: &str, method: &str, body: Option<Value>, event: Value) {
    let mut effect = json!({"kind":"request","path":path,"method":method,"event":event});
    if let Some(body) = body {
        effect["body"] = body;
    }
    effects.push(effect);
}

fn label<'a>(labels: &'a Value, key: &'a str) -> &'a str {
    labels[key].as_str().unwrap_or(key)
}

fn card<'a>(state: &'a Value, kind: &str, id: &Value) -> &'a Value {
    rows(&state[kind])
        .iter()
        .find(|item| item["model_id"] == *id)
        .unwrap_or(&Value::Null)
}

fn start(state: &mut Value) {
    state["busy"] = json!(true);
    state["error"] = Value::Null;
    state["error_key"] = Value::Null;
    state["notice"] = Value::Null;
}

fn reload(state: &mut Value, effects: &mut Vec<Value>) {
    let revision = state["revision"].as_u64().unwrap_or_default() + 1;
    state["revision"] = json!(revision);
    request(
        effects,
        &format!("{MODELS}?status=all"),
        "GET",
        None,
        json!({"type":"models","revision":revision}),
    );
    request(
        effects,
        BUDGET,
        "GET",
        None,
        json!({"type":"budgets","revision":revision}),
    );
}

fn draft(budget: &Value) -> Value {
    let preferred = |key: &str, fallback: &str| {
        budget
            .get(key)
            .filter(|value| value.is_object())
            .or_else(|| budget.get(fallback))
            .cloned()
            .unwrap_or_else(|| json!({}))
    };
    let mut resources = preferred("resources", "default_resources");
    if let Some(resources) = resources.as_object_mut() {
        for (key, _) in RESOURCES {
            resources.entry(key).or_insert(json!(0));
        }
    }
    json!({"id":budget["model_id"],"mode":if budget["mode"]=="direct"{"direct"}else{"calibrated"},
        "resources":resources,"limits":preferred("limits","default_limits"),"default":budget["default_resources"],
        "confirmed":false})
}

fn calibration(state: &Value) -> Result<Value, &'static str> {
    let draft = &state["draft"];
    let id = &draft["id"];
    if draft["mode"] == "direct" {
        return Ok(json!({"model_id":id,"mode":"direct"}));
    }
    let resources = &draft["resources"];
    let value = |key| resources[key].as_u64().unwrap_or_default();
    if value("cpu_millicores") == 0 || value("memory_mib") == 0 {
        return Err("CPU 和内存预算必须大于 0");
    }
    if value("gpu_memory_mib") > 0 && value("gpu_slots") == 0 {
        return Err("设置显存预算时必须设置 GPU 槽位");
    }
    let limits = &draft["limits"];
    for (key, _) in LIMITS {
        if limits[key]
            .as_u64()
            .is_none_or(|value| value == 0 && key != "options.num_gpu")
        {
            return Err("运行上限必须是正数");
        }
    }
    Ok(json!({"model_id":id,"mode":"calibrated","resources":resources,"limits":limits}))
}

fn notify(effects: &mut Vec<Value>, name: &str, value: Value) {
    effects.push(json!({"kind":"notify","name":name,"value":value}));
}

pub(crate) fn update(bytes: &[u8]) -> Value {
    let Ok(input) = serde_json::from_slice::<Value>(bytes) else {
        return Value::Null;
    };
    let labels = &input["labels"];
    let event = &input["event"];
    let kind = field(&event["type"]);
    if kind == "labels" {
        return json!(
            LABELS
                .iter()
                .copied()
                .chain(RESOURCES.into_iter().chain(LIMITS).map(|(_, label)| label))
                .collect::<Vec<_>>()
        );
    }
    let mut state = input["state"].clone();
    if state.is_null() {
        state = json!({"status":"all","versions":{}});
    }
    let enabled = input["context"]["enabled"] == true;
    let mut effects = Vec::new();
    if state["enabled"] != enabled {
        state["enabled"] = json!(enabled);
        state["error"] = Value::Null;
        state["error_key"] = Value::Null;
        if enabled {
            reload(&mut state, &mut effects);
        }
    }
    if kind == "localize" {
        state["notice"] = Value::Null;
    }
    handle(&mut state, &mut effects, event, labels);
    let html = if enabled {
        render(&state, labels)
    } else {
        String::new()
    };
    json!({"html":html,"state":state,"effects":effects})
}

fn handle(state: &mut Value, effects: &mut Vec<Value>, event: &Value, labels: &Value) {
    let kind = field(&event["type"]);
    let id = &event["value"];
    let busy = state["busy"] == true;
    match kind {
        "models" | "budgets" if event["revision"] == state["revision"] => {
            if event["ok"] == true {
                state[kind] = if kind == "models" {
                    event["value"].clone()
                } else {
                    event["value"]["items"].clone()
                };
            } else if kind == "models" {
                state["error"] = event["message"].clone();
            } else if event["session_error"] != true {
                state["budgets"] = json!([]);
            }
        }
        "search" | "status" => state[kind] = id.clone(),
        "pull" | "import" | "lifecycle" => notify(effects, "tab", json!(kind)),
        "export_weights" => notify(effects, "export_weights", id.clone()),
        "append" => {
            let model = card(state, "models", id);
            if !model.is_null() {
                notify(effects, "append", model.clone());
            }
        }
        "copy" => effects.push(json!({"kind":"copy","text":id,"event":{"type":"copied"}})),
        "copied" if event["ok"] == true => state["notice"] = json!({"key":"已复制"}),
        "copied" => state["error_key"] = json!("复制失败"),
        "close_files" => state["files"] = Value::Null,
        "open_budget" if !busy => {
            let budget = card(state, "budgets", id);
            if !budget.is_null() {
                state["draft"] = draft(budget);
            }
        }
        "close_budget" => state["draft"] = Value::Null,
        "budget_mode" if !state["draft"].is_null() => state["draft"]["mode"] = id.clone(),
        "budget_confirm" if !state["draft"].is_null() => state["draft"]["confirmed"] = id.clone(),
        "budget_resources" | "budget_limits" if !state["draft"].is_null() => {
            let group = kind.trim_start_matches("budget_");
            let key = field(&event["action"]);
            state["draft"][group][key] = id.clone();
        }
        "save_budget" if !busy && state["draft"]["confirmed"] == true => {
            start(state);
            match calibration(state) {
                Ok(body) => request(
                    effects,
                    &format!("{BUDGET}/calibrate"),
                    "POST",
                    Some(body),
                    json!({"type":"done","action":"save_budget","mode":state["draft"]["mode"]}),
                ),
                Err(key) => {
                    state["busy"] = json!(false);
                    state["error_key"] = json!(key);
                }
            }
        }
        "remove" | "restore" if !busy => {
            let (key, title) = if kind == "remove" {
                ("确认删除模型", field(&card(state, "models", id)["name"]))
            } else {
                ("恢复默认预算", field(id))
            };
            if !title.is_empty() {
                effects.push(
                    json!({"kind":"confirm","text":format!("{} {title}?",label(labels,key)),
                    "event":{"type":"confirmed","action":kind,"model_id":id}}),
                );
            }
        }
        "confirmed" if event["ok"] == true && !busy => {
            start(state);
            let id = field(&event["model_id"]);
            let action = field(&event["action"]);
            if action == "remove" {
                request(
                    effects,
                    &format!("{MODELS}?model_id={}", encode_path_segment(id)),
                    "DELETE",
                    None,
                    json!({"type":"done","action":action}),
                );
            } else {
                request(
                    effects,
                    &format!("{BUDGET}/restore"),
                    "POST",
                    Some(json!({"model_id":id})),
                    json!({"type":"done","action":"restore"}),
                );
            }
        }
        "inspect" | "check_one" | "check_all" | "update" | "sync" if !busy => {
            let model_id = encode_path_segment(field(id));
            let (suffix, method) = match kind {
                "inspect" => (format!("files?model_id={model_id}"), "GET"),
                "check_one" => (format!("check-update?model_id={model_id}"), "POST"),
                "check_all" => ("check-updates".into(), "POST"),
                "update" => (format!("update?model_id={model_id}"), "POST"),
                _ => ("sync".into(), "POST"),
            };
            start(state);
            request(
                effects,
                &format!("{MODELS}/{suffix}"),
                method,
                (method == "POST").then(|| json!({})),
                json!({"type":"done","action":kind,"model_id":id}),
            );
        }
        "done" => done(state, effects, event),
        _ => {}
    }
}

fn done(state: &mut Value, effects: &mut Vec<Value>, event: &Value) {
    state["busy"] = json!(false);
    if event["ok"] != true {
        state["error"] = event["message"].clone();
        return;
    }
    let value = &event["value"];
    match field(&event["action"]) {
        "inspect" => state["files"] = value.clone(),
        "check_one" => state["versions"][field(&event["model_id"])] = value.clone(),
        "check_all" => {
            state["versions"] = json!({});
            for check in rows(&value["results"]) {
                state["versions"][field(&check["model_id"])] = check.clone();
            }
        }
        "update" => notify(effects, "tab", json!("tasks")),
        "remove" => reload(state, effects),
        "restore" => {
            state["notice"] = json!({"key":"已恢复默认预算"});
            reload(state, effects);
        }
        "sync" => {
            state["notice"] = json!({"key":"同步完成","count":value["synced"]});
            reload(state, effects);
        }
        "save_budget" => {
            state["draft"] = Value::Null;
            state["notice"] = json!({"key":if event["mode"]=="direct"{"该模型已直接放行，不再参与调度准入"}else{"模型预算已校准"}});
            reload(state, effects);
        }
        _ => {}
    }
}

fn disabled(value: bool) -> &'static str {
    if value { " disabled" } else { "" }
}

fn button(html: &mut String, title: &str, kind: &str, id: &str, blocked: bool) {
    let style = if kind == "remove" { "danger" } else { "" };
    write!(html,r#"<button type="button" class="{style}" data-action="{kind}" data-value="{}"{}>{}</button>"#,
        escape_markup(id),disabled(blocked),escape_markup(title)).unwrap();
}

fn budget_key(value: &str) -> String {
    let name = value.strip_prefix("ollama://").unwrap_or(value);
    if name
        .rsplit('/')
        .next()
        .is_some_and(|leaf| leaf.contains(':'))
    {
        name.into()
    } else {
        format!("{name}:latest")
    }
}

fn resource_label(value: &Value) -> String {
    if value.is_null() {
        return "—".into();
    }
    format!(
        "{:.1} vCPU · {} MiB · {} GPU · {} MiB",
        value["cpu_millicores"].as_f64().unwrap_or_default() / 1000.0,
        value["memory_mib"],
        value["gpu_slots"],
        value["gpu_memory_mib"]
    )
}

fn render_budget_rows(html: &mut String, budgets: &[&Value], labels: &Value, busy: bool) {
    if budgets.is_empty() {
        return;
    }
    let l = |key| escape_markup(label(labels, key));
    write!(html,r#"<div class="hub-budget"><div class="hub-budget-head"><strong>{}</strong><small>{}</small></div>"#,
        l("模型预算"),l("调度器按预算为模型分配 CPU、内存和 GPU")).unwrap();
    for budget in budgets {
        let id = field(&budget["model_id"]);
        let direct = budget["mode"] == "direct";
        let (mode, class) = if direct {
            ("直接放行", "pulling")
        } else if budget["calibrated"] == true {
            ("已校准", "downloaded")
        } else {
            ("自动估算", "ready")
        };
        let summary = if direct {
            l("跳过调度准入，请求直接发送到 Ollama")
        } else {
            escape_markup(&resource_label(&budget["resources"]))
        };
        write!(html,r#"<div class="hub-budget-row"><div class="hub-budget-info"><span>{}</span><span class="hub-state {class}">{}</span><code>{summary}</code>"#,
            escape_markup(field(&budget["role"])),l(mode)).unwrap();
        if !direct && !budget["limits"].is_null() {
            write!(
                html,
                r#"<small class="hub-budget-limits">{} {} · {} {} token</small>"#,
                l("上下文"),
                budget["limits"]["options.num_ctx"]
                    .as_u64()
                    .map_or("—".into(), |v| v.to_string()),
                l("最大输出"),
                budget["limits"]["max_tokens"]
                    .as_u64()
                    .map_or("—".into(), |v| v.to_string())
            )
            .unwrap();
        }
        html.push_str(r#"</div><div class="hub-actions">"#);
        button(html, label(labels, "校准预算"), "open_budget", id, busy);
        if budget["mode"] != "automatic" {
            button(html, label(labels, "恢复默认"), "restore", id, busy);
        }
        html.push_str("</div></div>");
    }
    html.push_str("</div>");
}

pub(super) fn file_size(value: &Value) -> String {
    let Some(mut value) = value.as_f64() else {
        return "—".into();
    };
    for (i, unit) in ["B", "KiB", "MiB", "GiB", "TiB"].into_iter().enumerate() {
        if value < 1024.0 || unit == "TiB" {
            return format!("{:.*} {unit}", usize::from(i > 0), value);
        }
        value /= 1024.0;
    }
    unreachable!()
}

fn fmt_error(state: &Value, labels: &Value) -> String {
    if let Some(key) = state["error_key"].as_str() {
        escape_markup(label(labels, key))
    } else {
        escape_markup(field(&state["error"]))
    }
}

fn render_card(html: &mut String, model: &Value, state: &Value, labels: &Value) {
    let l = |key| escape_markup(label(labels, key));
    let id = field(&model["model_id"]);
    let source = field(&model["source"]);
    let phase = field(&model["status"]);
    let ready = phase == "ready";
    let busy = state["busy"] == true;
    let path = model["access_path"]
        .as_str()
        .filter(|path| !path.is_empty())
        .unwrap_or(field(&model["path"]));
    write!(html,r#"<article class="panel hub-card"><div class="hub-card-title"><h3>{}</h3><span class="hub-state {}">{}</span></div><code>{}</code><p>{} · {} · {}</p><label>{}</label><div class="hub-path"><code>{}</code>"#,
        escape_markup(field(&model["name"])),escape_markup(phase),l(phase),escape_markup(id),escape_markup(source),
        file_size(&model["size"]),escape_markup(model["version"].as_str().unwrap_or("—")),l("共享访问路径"),escape_markup(path)).unwrap();
    let unavailable = phase == "failed" && model["_scan_empty"] == true;
    button(html, label(labels, "复制"), "copy", path, unavailable);
    html.push_str("</div>");
    if unavailable {
        write!(html, r#"<p class="hub-error">{}</p>"#, l(UNAVAILABLE)).unwrap();
    }
    if let Some(files) = model["files"].as_array() {
        write!(
            html,
            "<p>{}: {} · {}</p>",
            l("已选择文件"),
            files.len(),
            l(PARTIAL)
        )
        .unwrap();
    }
    let check = &state["versions"][id];
    if !check.is_null() {
        let text = check["error"]
            .as_str()
            .filter(|value| !value.is_empty())
            .unwrap_or(label(
                labels,
                if check["has_update"] == true {
                    "有可用更新"
                } else {
                    "已是最新版本"
                },
            ));
        write!(
            html,
            "<p>{} {}</p>",
            escape_markup(text),
            escape_markup(field(&check["latest_version"]))
        )
        .unwrap();
    }
    let key = budget_key(id);
    let budgets = rows(&state["budgets"])
        .iter()
        .filter(|budget| budget_key(field(&budget["repository_model_id"])) == key)
        .collect::<Vec<_>>();
    render_budget_rows(html, &budgets, labels, busy);
    html.push_str(r#"<div class="hub-actions">"#);
    button(html, label(labels, "导出权重"), "export_weights", id, busy || !ready);
    if source != "ollama" {
        button(html, label(labels, "查看文件"), "inspect", id, busy || unavailable);
        if ready {
            button(html, label(labels, "追加文件"), "append", id, false);
        }
    }
    button(
        html,
        label(labels, "检查更新"),
        "check_one",
        id,
        busy || !ready,
    );
    button(
        html,
        label(labels, "更新模型"),
        "update",
        id,
        busy || !ready,
    );
    button(html, label(labels, "查看接入状态"), "lifecycle", "", false);
    button(
        html,
        label(labels, "删除"),
        "remove",
        id,
        busy || phase == "pulling",
    );
    html.push_str("</div></article>");
}

fn form_group(
    html: &mut String,
    group: &str,
    fields: &[(&str, &str)],
    values: &Value,
    labels: &Value,
) {
    html.push_str(r#"<div class="hub-form">"#);
    for (key, name) in fields {
        let value = values[key]
            .as_u64()
            .map_or(String::new(), |v| v.to_string());
        write!(html,r#"<label>{}<input type="number" min="0" step="1" required data-action="budget_{group}" data-event="input" data-operation="{key}" data-focus="budget-{group}:{key}" value="{value}"></label>"#,
            escape_markup(label(labels,name))).unwrap();
    }
    html.push_str("</div>");
}

fn render_draft(html: &mut String, state: &Value, labels: &Value) {
    let draft = &state["draft"];
    if draft.is_null() {
        return;
    }
    let l = |key| escape_markup(label(labels, key));
    let direct = draft["mode"] == "direct";
    let busy = state["busy"] == true;
    write!(html,r#"<div class="hub-modal-backdrop" data-self data-action="close_budget"><form class="panel hub-modal" role="dialog" aria-modal="true" aria-label="{}" data-submit="save_budget" data-scroll="budget-dialog"><h2>{}</h2><p><code>{}</code></p><p class="hub-warning" role="alert">{}</p>"#,
        l("校准模型预算"),l("校准模型预算"),escape_markup(field(&draft["id"])),
        l(if direct{DIRECT_WARNING}else{CALIBRATION_WARNING})).unwrap();
    let error = fmt_error(state, labels);
    if !error.is_empty() {
        write!(html, r#"<p class="error" role="alert">{error}</p>"#).unwrap();
    }
    html.push_str(r#"<div class="hub-scope">"#);
    for (id, key) in [
        ("calibrated", "手动预算"),
        ("direct", "不做限制（直接放行）"),
    ] {
        let checked = if draft["mode"] == id { " checked" } else { "" };
        write!(html,r#"<label><input type="radio" name="budget-mode" data-action="budget_mode" data-focus="budget-mode:{id}" value="{id}"{checked}>{}</label>"#,l(key)).unwrap();
    }
    html.push_str("</div>");
    if !direct {
        form_group(html, "resources", &RESOURCES, &draft["resources"], labels);
        if draft["default"].is_object() {
            write!(
                html,
                "<p><small>{}: {}</small></p>",
                l("自动估算"),
                escape_markup(&resource_label(&draft["default"]))
            )
            .unwrap();
        }
        write!(
            html,
            r#"<h3 class="hub-budget-subtitle">{}</h3><p><small>{}</small></p>"#,
            l("运行上限"),
            l(LIMIT_NOTE)
        )
        .unwrap();
        form_group(html, "limits", &LIMITS, &draft["limits"], labels);
    }
    let checked = if draft["confirmed"] == true {
        " checked"
    } else {
        ""
    };
    write!(html,r#"<label class="hub-check"><input type="checkbox" data-action="budget_confirm" data-focus="budget-confirm"{checked}>{}</label><div class="hub-actions"><button type="submit"{}>{}</button>"#,
        l("我已了解风险，确认应用该设置"),disabled(busy||draft["confirmed"]!=true),l(if busy{"保存中…"}else{"保存校准"})).unwrap();
    button(html, label(labels, "取消"), "close_budget", "", false);
    html.push_str("</div></form></div>");
}

fn render(state: &Value, labels: &Value) -> String {
    let l = |key| escape_markup(label(labels, key));
    let mut html = String::new();
    if state["draft"].is_null() {
        let error = fmt_error(state, labels);
        if !error.is_empty() {
            write!(html, r#"<p class="error" role="alert">{error}</p>"#).unwrap();
        }
    }
    if let Some(key) = state["notice"]["key"].as_str() {
        let count = state["notice"]["count"]
            .as_u64()
            .map_or(String::new(), |n| format!(" · {n}"));
        write!(
            html,
            r#"<p class="hub-notice" role="status">{}{count}</p>"#,
            l(key)
        )
        .unwrap();
    }
    if let Some(models) = state["models"].as_array() {
        let count = |phase: &str| Some(models.iter().filter(|m| m["status"] == phase).count());
        crate::workspace::metrics(
            &mut html,
            &[
                (label(labels, "本地模型"), Some(models.len()), "total"),
                (label(labels, "ready"), count("ready"), "success"),
                (label(labels, "pulling"), count("pulling"), "warning"),
                (label(labels, "failed"), count("failed"), "danger"),
            ],
        );
    }
    let query = field(&state["search"]);
    write!(html,r#"<section class="panel hub-toolbar"><input data-action="search" data-focus="search" data-event="input" placeholder="{0}" aria-label="{0}" value="{1}"><select data-action="status" data-focus="status" aria-label="{2}">"#,
        l("搜索模型"),escape_markup(query),l("状态")).unwrap();
    for status in ["all", "ready", "pulling", "failed", "deleting"] {
        let selected = if state["status"] == status {
            " selected"
        } else {
            ""
        };
        write!(
            html,
            r#"<option value="{status}"{selected}>{}</option>"#,
            l(status)
        )
        .unwrap();
    }
    html.push_str("</select>");
    button(
        &mut html,
        label(labels, "同步磁盘"),
        "sync",
        "",
        state["busy"] == true,
    );
    button(
        &mut html,
        label(labels, "检查全部更新"),
        "check_all",
        "",
        state["busy"] == true,
    );
    button(&mut html, label(labels, "拉取模型"), "pull", "", false);
    button(&mut html, label(labels, "压缩包导入"), "import", "", false);
    html.push_str(r#"</section><div class="hub-cards">"#);
    let query = query.to_lowercase();
    let mut found = false;
    for model in rows(&state["models"]) {
        if (state["status"] == "all" || state["status"] == model["status"])
            && format!("{} {}", field(&model["name"]), field(&model["model_id"]))
                .to_lowercase()
                .contains(&query)
        {
            found = true;
            render_card(&mut html, model, state, labels);
        }
    }
    html.push_str("</div>");
    if !found {
        write!(
            html,
            r#"<p class="panel hub-empty">{}</p>"#,
            l("暂无本地模型")
        )
        .unwrap();
    }
    let files = &state["files"];
    if !files.is_null() {
        write!(
            html,
            r#"<section class="panel hub-card"><div class="hub-card-title"><h3>{} · {}</h3>"#,
            escape_markup(field(&files["model_id"])),
            l("本地文件")
        )
        .unwrap();
        button(&mut html, label(labels, "关闭"), "close_files", "", false);
        html.push_str(r#"</div><div class="hub-file-list" data-scroll="local-files">"#);
        for file in rows(&files["files"]) {
            write!(
                html,
                "<div><code>{}</code><span>{}</span></div>",
                escape_markup(field(&file["path"])),
                file_size(&file["size"])
            )
            .unwrap();
        }
        html.push_str("</div></section>");
    }
    render_draft(&mut html, state, labels);
    html
}
