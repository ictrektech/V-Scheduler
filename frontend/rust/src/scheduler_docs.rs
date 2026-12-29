use crate::{api_contract, deployment_examples, escape_markup, field, icons::icon};
use serde_json::{Value, json};
use std::fmt::Write;

const GROUPS: &[&str] = &[
    "公开发现",
    "任务接口",
    "资源许可",
    "节点与执行",
    "应用后端部署",
    "分节点后端",
    "管理接口",
];
const LABELS: &[&str] = &[
    "从 VAI 空间打开 V-Scheduler，按提示确认 VOS 授权。等待确认期间不会重复请求。点窗口标题切换页面，取消后可点「重试连接」。接口和权限不变。",
    "仅展示当前已实现接口；完整设计中的后续能力不在此处宣称可用。",
    "云端模型不预约本地资源；网关的本机/纳管远端 HTTP、SSE、WebSocket 和异步创建先准入。delegated 须核验任务、用户、节点及父预算；未知停止保留预约。系统保留 RAM、CPU 与显存余量，模型须批准输入和资源参数上限。",
    "获取 OpenAPI",
    "正式 host alias : 内部端口",
    "兼容别名",
    "网关代理",
    "兼容",
    "正在加载接口文档",
    "接口文档暂时无法更新，当前显示上次读取的版本。",
    "接口文档暂时无法读取，正在重试。",
    "重试读取",
    "认证",
    "使用服务身份的 Bearer token。工作节点使用独立身份，管理员令牌只用于管理操作。",
    "此接口公开，无需访问令牌。",
    "请求参数",
    "字段",
    "类型",
    "必填",
    "可选",
    "请求示例",
    "已复制",
    "复制",
    "每个提交使用稳定的 Idempotency-Key；超时后保留原键重试。",
    "响应",
    "部署操作异步执行。请查询状态，实例运行后使用 endpoint。",
    "成功受理不代表计算完成。取消受理后，须等待停止确认。",
    "文档加载失败",
    "试调用发现接口",
    "复制失败",
];
const EXAMPLES: &[(&str, &str)] = &[
    ("heading", "应用后端镜像准备和部署示例"),
    (
        "preparation",
        "应用为不同 Profile 发布自己的镜像标签，按目标节点架构和加速器构建。后端在容器内监听 0.0.0.0:8080；使用不同端口时，在部署请求里填写实际端口。",
    ),
    ("platform", "镜像平台"),
    ("example", "示例镜像"),
    (
        "registered",
        "已登记的计算节点对所有已认证的 VOS 应用可见。应用在已安装的 Compose 中声明各 Profile 的发布镜像，部署时直接选择匹配的节点。",
    ),
    ("catalog", "应用发布镜像清单示例"),
    (
        "deploy",
        "应用向 POST /backend-deployments 发送所选镜像和参数，轮询 GET /backend-deployments/{id}。状态为 running 时使用 endpoint。集群路径需要已登记的受信 VOS 集群成员，SSH 路径需要已保存的 SSH 连接。",
    ),
    ("ssh", "部署到 SSH 节点"),
    ("cluster", "部署到其他 VOS 集群成员"),
    (
        "configuration",
        "后端镜像把 V_SCHEDULER_BACKEND_CONFIG_B64 解码为 UTF-8 JSON，再读取 workers、batch_size 等自己的配置。CPU 和内存字段限制容器使用量。应用凭据通过各自的机密配置渠道管理。",
    ),
    ("transfer", "跨节点模型权重传输"),
    (
        "nfs",
        "开启 NFS 的 SSH 节点会把主节点权重只读挂到应用后端的 /modelhub-shared。应用可直接使用共享文件。支持部署通道的 worker 也可按模型 ID 从 NFS 或目标 Model Hub 生成清单。",
    ),
    (
        "fallback",
        "应用先探测目标节点的只读 Model Hub。共享不可用时，从主应用通过 Scheduler 部署通道按字节偏移续传权重；目标 worker 校验 SHA-256 后使用自己的持久卷。",
    ),
    ("download", "下载权重传输规范"),
];
fn rows(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}
fn label(labels: &Value, key: &str) -> String {
    escape_markup(labels[key].as_str().unwrap_or(key))
}
fn escape(value: &Value) -> String {
    escape_markup(field(value))
}
fn group(path: &str) -> &'static str {
    if matches!(path, "/discovery" | "/openapi.json") {
        GROUPS[0]
    } else if path.starts_with("/tasks") || path == "/events" {
        GROUPS[1]
    } else if path.starts_with("/permits") {
        GROUPS[2]
    } else if path.starts_with("/workers") || path.starts_with("/attempts") {
        GROUPS[3]
    } else if path.starts_with("/backend-deploy") {
        GROUPS[4]
    } else if path.starts_with("/ollama-nodes") {
        GROUPS[5]
    } else {
        GROUPS[6]
    }
}
fn transfer(path: &str) -> bool {
    if let Some(suffix) = path.strip_prefix("/backend-deployments/{id}/") {
        let kind = suffix.split('/').next().unwrap_or_default();
        matches!(kind, "model-hub" | "transfers" | "models")
    } else {
        path == "/ollama-nodes/{id}/transfers" || path.starts_with("/ollama-nodes/{id}/transfers/")
    }
}
fn operation_key(method: &str, path: &str) -> String {
    format!("{} {path}", method.to_ascii_uppercase())
}
fn operations(spec: &Value, transfers_only: bool) -> Vec<(&str, &str, &Value)> {
    spec["paths"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(path, _)| !transfers_only || transfer(path))
        .flat_map(|(path, methods)| {
            methods
                .as_object()
                .into_iter()
                .flatten()
                .filter(|(method, _)| {
                    matches!(method.as_str(), "get" | "post" | "put" | "patch" | "delete")
                })
                .map(move |(method, operation)| (path.as_str(), method.as_str(), operation))
        })
        .collect()
}
fn selected<'a>(
    operations: &[(&'a str, &'a str, &'a Value)],
    id: &Value,
) -> Option<(&'a str, &'a str, &'a Value)> {
    operations
        .iter()
        .copied()
        .find(|(path, method, _)| *id == operation_key(method, path))
        .or_else(|| operations.first().copied())
}
fn resolve<'a>(spec: &'a Value, schema: &'a Value) -> &'a Value {
    if let Some(reference) = schema["$ref"]
        .as_str()
        .and_then(|reference| reference.strip_prefix('#'))
    {
        spec.pointer(reference).unwrap_or(schema)
    } else {
        schema
    }
}
fn secure(op: &Value) -> bool {
    !rows(&op["security"]).is_empty()
}
fn idempotent(op: &Value) -> bool {
    rows(&op["parameters"])
        .iter()
        .any(|item| item["name"] == "Idempotency-Key")
}
fn sample<'a>(op: &'a Value, schema: &'a Value) -> &'a Value {
    op.get("x-example")
        .or_else(|| schema.get("example"))
        .unwrap_or(&Value::Null)
}
fn code(
    op: &Value,
    schema: &Value,
    path: &str,
    method: &str,
    json_only: bool,
    origin: &str,
    base: &str,
) -> String {
    let sample = sample(op, schema);
    let blank = json!({});
    let sample = if sample.is_null() { &blank } else { sample };
    if json_only {
        return serde_json::to_string_pretty(sample).unwrap();
    }
    let mut code = format!(
        "curl -X {} '{}{}{}'",
        method.to_ascii_uppercase(),
        origin,
        base,
        path.trim_start_matches('/')
    );
    if secure(op) {
        code.push_str(" \\\n  -H 'Authorization: Bearer <service-access-token>'");
    }
    if idempotent(op) {
        code.push_str(" \\\n  -H 'Idempotency-Key: stable-business-key'");
    }
    if !op["requestBody"].is_null() {
        write!(
            code,
            " \\\n  -H 'Content-Type: application/json' \\\n  -d '{}'",
            sample.to_string().replace('\'', "'\"'\"'")
        )
        .unwrap();
    }
    code
}
fn fetch(state: &mut Value, effects: &mut Vec<Value>) {
    if state["loading"] != true {
        state["loading"] = json!(true);
        effects.push(json!({"kind":"request","path":"openapi.json","event":{"type":"loaded"}}));
    }
}
pub(crate) fn update(bytes: &[u8]) -> Value {
    let Ok(input) = serde_json::from_slice::<Value>(bytes) else {
        return Value::Null;
    };
    let context = &input["context"];
    let event = &input["event"];
    let kind = field(&event["type"]);
    if kind == "labels" {
        return json!(
            LABELS
                .iter()
                .chain(GROUPS)
                .copied()
                .chain(EXAMPLES.iter().map(|(_, title)| *title))
                .collect::<Vec<_>>()
        );
    }
    let active = context["active"] == true;
    let transfer = context["transfer"] == true;
    let mut state = input["state"].clone();
    if state.is_null() {
        state = json!({"chosen":"GET /discovery","transfer_chosen":"POST /backend-deployments/{id}/transfers",
        "format":"curl","copy_epoch":0});
    }
    let mut effects = Vec::new();
    if state["preferred_revision"] != context["operation_revision"] {
        state["preferred_revision"] = context["operation_revision"].clone();
        if let Some(preferred) = context["operation"]
            .as_str()
            .filter(|value| !value.is_empty())
        {
            state["chosen"] = json!(preferred);
        }
    }
    if state["active"] != active && active && (state["spec"].is_null() || state["error"] == true) {
        fetch(&mut state, &mut effects);
    }
    state["active"] = json!(active);
    let selection_key = if transfer {
        "transfer_chosen"
    } else {
        "chosen"
    };
    match kind {
        "refresh" if active => fetch(&mut state, &mut effects),
        "poll" if active && state["error"] == true => fetch(&mut state, &mut effects),
        "loaded" => {
            let payload = &event["value"];
            state["loading"] = json!(false);
            if event["ok"] == true && payload["openapi"].is_string() && payload["paths"].is_object()
            {
                state["spec"] = payload.clone();
                state["error"] = json!(false);
            } else {
                state["error"] = json!(true);
            }
        }
        "operation" => {
            state[selection_key] = event["value"].clone();
            state["result"] = Value::Null;
            state["checkout_error"] = json!(false);
        }
        "format" => state["format"] = event["value"].clone(),
        "try_discovery" => effects
            .push(json!({"kind":"request","path":"discovery","event":{"type":"discovery_loaded"}})),
        "discovery_loaded" => {
            state["result"] = if event["ok"] == true {
                event["value"].clone()
            } else {
                Value::Null
            };
            state["checkout_error"] = json!(event["ok"] != true);
        }
        "copy" => {
            let spec = &state["spec"];
            if let Some((path, method, op)) =
                selected(&operations(spec, transfer), &state[selection_key])
            {
                let schema = resolve(
                    spec,
                    &op["requestBody"]["content"]["application/json"]["schema"],
                );
                let value = code(
                    op,
                    schema,
                    path,
                    method,
                    state["format"] == "json",
                    field(&context["origin"]),
                    field(&context["base"]),
                );
                effects.push(json!({"kind":"copy","text":value,"event":{"type":"copied"}}));
            }
        }
        "copied" => {
            let revision = state["copy_epoch"].as_u64().unwrap_or_default() + 1;
            state["copy_epoch"] = json!(revision);
            state["copy_failed"] = json!(event["ok"] != true);
            state["copied"] = event["ok"].clone();
            effects.push(json!({"kind":"delay","milliseconds":1500,"event":{"type":"copy_expired","revision":revision}}));
        }
        "copy_expired" if event["revision"] == state["copy_epoch"] => {
            state["copied"] = json!(false)
        }
        _ => {}
    }
    let html = if active {
        render(&state, &input["labels"], context, transfer)
    } else {
        String::new()
    };
    json!({"html":html,"state":state,"effects":effects})
}

fn examples(labels: &Value, context: &Value, transfer: bool) -> String {
    let names: serde_json::Map<String, Value> = EXAMPLES
        .iter()
        .map(|(key, title)| {
            (
                key.to_string(),
                json!(labels[title].as_str().unwrap_or(title)),
            )
        })
        .collect();
    let value = deployment_examples::render(
        json!({"labels":names,"onlyTransfer":transfer,"guide":context["guide"]})
            .to_string()
            .as_bytes(),
    );
    field(&value).to_owned()
}
fn chip(method: &str) -> String {
    format!(
        r#"<span class="method {method}">{}</span>"#,
        method.to_ascii_uppercase()
    )
}
fn render_index(html: &mut String, labels: &Value, operations: &[(&str, &str, &Value)], key: &str) {
    html.push_str(r#"<div class="api-index" data-scroll="scheduler-api-index">"#);
    for name in GROUPS {
        let items: Vec<_> = operations
            .iter()
            .filter(|(path, _, _)| group(path) == *name)
            .collect();
        if items.is_empty() {
            continue;
        }
        write!(html, "<section><h3>{}</h3>", label(labels, name)).unwrap();
        for (path, method, _) in items {
            let id = operation_key(method, path);
            let active = if id == key { "active" } else { "" };
            let id = escape_markup(&id);
            write!(html,r#"<button class="{active}" type="button" data-action="operation" data-focus="operation:{id}" data-value="{id}">{}<code>{}</code></button>"#,
                chip(method),escape_markup(path)).unwrap();
        }
        html.push_str("</section>");
    }
    html.push_str("</div>");
}
fn render_parameters(html: &mut String, labels: &Value, spec: &Value, schema: &Value) {
    let Some(properties) = schema["properties"]
        .as_object()
        .filter(|values| !values.is_empty())
    else {
        return;
    };
    write!(html,r#"<section class="doc-section"><h3>{}</h3><table class="fields"><thead><tr><th>{}</th><th>{}</th><th></th></tr></thead><tbody>"#,
        label(labels,"请求参数"),label(labels,"字段"),label(labels,"类型")).unwrap();
    for (name, value) in properties {
        let resolved = resolve(spec, value);
        let required = rows(&schema["required"]).iter().any(|field| field == name);
        let kind = resolved["type"].as_str().unwrap_or("object");
        write!(
            html,
            r#"<tr><td><code>{}</code></td><td>{}</td><td><span class="{}">{}</span></td></tr>"#,
            escape_markup(name),
            escape_markup(kind),
            if required { "required" } else { "" },
            label(labels, if required { "必填" } else { "可选" })
        )
        .unwrap();
    }
    html.push_str("</tbody></table></section>");
}
fn render_operation(
    html: &mut String,
    state: &Value,
    labels: &Value,
    context: &Value,
    path: &str,
    method: &str,
    op: &Value,
) {
    let locale = field(&context["locale"]);
    let title = op["x-title"][locale]
        .as_str()
        .filter(|title| !title.is_empty())
        .unwrap_or(field(&op["summary"]));
    let text = op["x-description"][locale]
        .as_str()
        .filter(|text| !text.is_empty())
        .unwrap_or(field(&op["description"]));
    let scope = op["x-required-scope"]
        .as_str()
        .filter(|value| !value.is_empty())
        .or_else(|| op["x-role"].as_str())
        .unwrap_or(if secure(op) { "bearerAuth" } else { "public" });
    write!(html,r#"<div class="api-content"><div class="endpoint-title">{}<code>{}</code></div><h2>{}</h2><p>{}</p><section class="doc-section"><h3>{}</h3><p>{}</p><div class="auth-line">{}<code>{}</code></div></section>"#,
        chip(method),escape_markup(path),escape_markup(title),escape_markup(text),label(labels,"认证"),
        label(labels,if secure(op){"使用服务身份的 Bearer token。工作节点使用独立身份，管理员令牌只用于管理操作。"}else{"此接口公开，无需访问令牌。"}),
        icon("shield"),escape_markup(scope)).unwrap();
    let spec = &state["spec"];
    let schema = resolve(
        spec,
        &op["requestBody"]["content"]["application/json"]["schema"],
    );
    render_parameters(html, labels, spec, schema);
    write!(html,r#"<section class="doc-section"><div class="section-head"><h3>{}</h3><button type="button" class="quiet small" data-action="copy" data-focus="copy">{}{}</button></div><div class="code-tabs">"#,
        label(labels,"请求示例"),icon("copy"),label(labels,if state["copied"]==true{"已复制"}else{"复制"})).unwrap();
    for (key, title) in [("curl", "cURL"), ("json", "JSON")] {
        let active = if state["format"] == key { "active" } else { "" };
        write!(html,r#"<button type="button" class="{active}" data-action="format" data-focus="format:{key}" data-value="{key}">{title}</button>"#).unwrap();
    }
    let display = code(
        op,
        schema,
        path,
        method,
        state["format"] == "json",
        field(&context["origin"]),
        field(&context["base"]),
    );
    write!(
        html,
        r#"</div><pre class="code-block">{}</pre>"#,
        escape_markup(&display)
    )
    .unwrap();
    if idempotent(op) {
        write!(
            html,
            r#"<p class="doc-note">{}</p>"#,
            label(
                labels,
                "每个提交使用稳定的 Idempotency-Key；超时后保留原键重试。"
            )
        )
        .unwrap();
    }
    if state["copy_failed"] == true {
        write!(html, r#"<p role="alert">{}</p>"#, label(labels, "复制失败")).unwrap();
    }
    write!(
        html,
        r#"</section><section class="doc-section"><h3>{}</h3>"#,
        label(labels, "响应")
    )
    .unwrap();
    if path.starts_with("/backend-deployments") && !transfer(path) {
        write!(
            html,
            "<p>{}</p>",
            label(
                labels,
                "部署操作异步执行。请查询状态，实例运行后使用 endpoint。"
            )
        )
        .unwrap();
    } else if !path.starts_with("/backend-deploy") {
        write!(
            html,
            "<p>{}</p>",
            label(
                labels,
                "成功受理不代表计算完成。取消受理后，须等待停止确认。"
            )
        )
        .unwrap();
    }
    html.push_str(r#"<div class="response-codes">"#);
    for response in op["responses"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(code, _)| code)
    {
        write!(html, "<code>{}</code>", escape_markup(response)).unwrap();
    }
    html.push_str("</div>");
    let contract = api_contract::render(
        json!({"spec":spec,"operation":op,"language":locale})
            .to_string()
            .as_bytes(),
    );
    if contract.is_string() {
        html.push_str(field(&contract));
    } else {
        write!(
            html,
            r#"<p role="status">{}</p>"#,
            label(labels, "文档加载失败")
        )
        .unwrap();
    }
    if path == "/discovery" {
        write!(
            html,
            r#"<button type="button" class="quiet" data-action="try_discovery">{}{}</button>"#,
            icon("play"),
            label(labels, "试调用发现接口")
        )
        .unwrap();
    }
    if !state["result"].is_null() {
        write!(
            html,
            r#"<pre class="code-block">{}</pre>"#,
            escape_markup(&serde_json::to_string_pretty(&state["result"]).unwrap())
        )
        .unwrap();
    }
    if state["checkout_error"] == true {
        write!(
            html,
            r#"<p role="status">{}</p>"#,
            label(labels, "文档加载失败")
        )
        .unwrap();
    }
    html.push_str("</section></div>");
}
fn render(state: &Value, labels: &Value, context: &Value, transfer_only: bool) -> String {
    let l = |key| label(labels, key);
    let mut html = String::new();
    if transfer_only {
        html.push_str(&examples(labels, context, true));
    } else {
        write!(html,r#"<section class="api-intro"><div>{}<h2>V-Scheduler API <span>v1</span></h2><p>{}</p><p>{}</p><p>{}</p></div><a class="quiet button" href="{}openapi.json" target="_blank" rel="noopener">{}</a></section>"#,
            icon("code"),l("从 VAI 空间打开 V-Scheduler，按提示确认 VOS 授权。等待确认期间不会重复请求。点窗口标题切换页面，取消后可点「重试连接」。接口和权限不变。"),l("仅展示当前已实现接口；完整设计中的后续能力不在此处宣称可用。"),
            l("云端模型不预约本地资源；网关的本机/纳管远端 HTTP、SSE、WebSocket 和异步创建先准入。delegated 须核验任务、用户、节点及父预算；未知停止保留预约。系统保留 RAM、CPU 与显存余量，模型须批准输入和资源参数上限。"),
            escape(&context["base"]),l("获取 OpenAPI")).unwrap();
    }
    write!(html,r#"<section class="panel integration-guide"><h3>{}</h3><p><code>http://v-scheduler:38120/api/v1</code></p><p>{}：<code>v-scheduler-backend:38120</code> · <code>v-scheduler-frontend:38120</code></p><p>{}：<code>http://v-scheduler:8080/scheduler/api/v1</code></p><p>{}：<code>http://v-scheduler-gateway:8080/scheduler/api/v1</code> · <code>http://v-router:8080/scheduler/api/v1</code> · <code>http://v-router-backend:8080/scheduler/api/v1</code></p></section>"#,
        l("正式 host alias : 内部端口"),l("兼容别名"),l("网关代理"),l("兼容")).unwrap();
    if !transfer_only {
        html.push_str(if field(&context["locale"]).starts_with("zh") {
            concat!("<p>节点管理按 SSH 节点统计在线与离线数量，未绑定 SSH 的集群成员单列。权重管理统计全部已加载的本地模型，镜像仓库分别统计仓库、标签与宿主机镜像。搜索只筛选列表。宿主机镜像数量为 — 时请检查宿主机访问权限。这些汇总复用原有接口和权限。</p>", include_str!("task_guide.zh.html"))
        } else {
            concat!("<p>Nodes counts online and offline SSH nodes separately from cluster members without an SSH binding. Model weights counts all loaded local models. The registry counts repositories, tags and host images separately. Search filters the lists only. If the host image count is —, check host access. These summaries use existing APIs and permissions.</p>", include_str!("task_guide.en.html"))
        });
        html.push_str(if field(&context["locale"]).starts_with("zh") {
            "<p>推理部署 → 部署列表显示最近错误（last_error）。打开详情，在「运行与步骤」查看每次运行及节点步骤的 error。后台刷新会保留阅读位置。推理部署或镜像仓库暂时不可用时，已加载的内容仍然可见，恢复连接后可继续操作。推理指标刷新失败时会提示数据可能过期，请等待自动重试。更换时间范围会重新查询，成功返回空结果时显示暂无数据。接口和权限不变。自动刷新会保留各错误框的滚动位置和步骤日志的展开状态。启动失败后若系统自动清理成功，状态显示已停止，列表仍显示失败步骤的错误，详情默认定位到失败的启动记录。其他情况下默认跟随最新运行，手动选择历史运行后保留该选择。仅调整界面，接口及权限不变。</p>"
        } else {
            "<p>Inference → Deployments shows the last error (last_error). Open a deployment and check Runs and steps for each run and node step error. Background refresh preserves your reading position. If Inference Deployment or Image Registry becomes unavailable, existing content stays visible and controls resume when the connection recovers. A warning marks stale inference metrics until the next successful refresh. Changing the time range starts a new query. A successful empty response shows no samples. APIs and permissions are unchanged. Auto-refresh preserves each error panel’s scroll position and keeps expanded step logs open. After automatic cleanup of a failed start, the stopped row retains the step error and details open the failed start. Otherwise the view follows the latest run until you select a historical run. This display change leaves APIs and permissions unchanged.</p>"
        });
        html.push_str(if field(&context["locale"]).starts_with("zh") {
            include_str!("stage_order.zh.html")
        } else {
            include_str!("stage_order.en.html")
        });
    }
    if state["loading"] == true && state["spec"].is_null() {
        write!(html, r#"<p role="status">{}</p>"#, l("正在加载接口文档")).unwrap();
    }
    if state["error"] == true {
        write!(html,r#"<div class="section panel" role="status"><span>{}</span> <button class="quiet" type="button" data-action="refresh"{}>{}</button></div>"#,
            l(if state["spec"].is_null(){"接口文档暂时无法读取，正在重试。"}else{"接口文档暂时无法更新，当前显示上次读取的版本。"}),
            if state["loading"]==true{" disabled"}else{""},l("重试读取")).unwrap();
    }
    let operations = operations(&state["spec"], transfer_only);
    let key = if transfer_only {
        "transfer_chosen"
    } else {
        "chosen"
    };
    if let Some((path, method, op)) = selected(&operations, &state[key]) {
        html.push_str(r#"<div class="api-layout">"#);
        render_index(&mut html, labels, &operations, &operation_key(method, path));
        render_operation(&mut html, state, labels, context, path, method, op);
        html.push_str("</div>");
        if !transfer_only && path.starts_with("/backend-deploy") {
            html.push_str(&examples(labels, context, false));
        }
    }
    html
}

#[cfg(test)]
mod task_docs_tests {
    use super::*;
    #[test]
    fn task_guide_is_localized_and_available_without_spec() {
        for (locale, title) in [
            ("zh-CN", "任务调度与状态上报"),
            ("en", "Task scheduling and status reports"),
        ] {
            let context = json!({"locale":locale});
            let html = render(&Value::Null, &Value::Null, &context, false);
            for key in [
                title,
                "audio.transcribe",
                "/tasks/status",
                "/tasks/{id}/retry",
                "RETRY_NOT_ALLOWED",
                "GET /statistics",
                "lifecycle-order",
                "lifecycle_order",
                "pre-start: parallel",
                "PUT /inference/runtime/deployments/{id}",
                if locale == "en" { "Node order by inference stage" } else { "推理部署的阶段节点顺序" },
            ] {
                assert!(html.contains(key), "{key}");
            }
            assert!(!render(&Value::Null, &Value::Null, &context, true).contains(title));
        }
    }
}
