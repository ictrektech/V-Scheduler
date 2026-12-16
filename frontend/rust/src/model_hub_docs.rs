use crate::{escape_markup, field};
use serde_json::{Value, json};
use std::fmt::Write;

const LAYOUT_LABELS: &[&str] = &[
    "权重目录约定",
    "主节点和分节点使用同样的目录结构。Model Hub 容器的根目录为 /data，应用后端的挂载根目录为 /modelhub-shared。宿主机目录由部署选择。",
    "HF 和 ModelScope 的 current 指向 snapshots/<revision>。需要固定某一版本时，使用校验过的快照路径。Ollama 保留原生 manifests 和 blobs。目标下载与 SSH 复制发布后使用相同的分类路径。",
    "应用怎样挂载和读取",
    "在「节点管理 → SSH 算力节点」选择「复用目标节点 Model Hub（无需 NFS）」。先准备目标权重，再启动或停启应用后端。",
    "应用用服务令牌查询部署的 Model Hub 状态。weight_transport=local 表示目标权重已只读挂载，nfs 表示主节点共享，ssh 或 copy 表示使用部署私有副本。",
    "支持本地权重清单的 worker 可按模型 ID 生成清单。提交并校验后再登记模型。共享不可用时，私有副本保存在部署卷中。",
    "分节点准备与续传",
    "目标下载、SSH 复制和 NFS 共用准备任务。失败后在「分节点后端」点「续传权重」。目标下载保留下载器的暂存数据，SSH 复制从目标机确认的偏移继续，NFS 重新校验共享文件。",
    "跨节点模型权重传输",
];

pub(crate) fn weight_layout(bytes: &[u8]) -> Value {
    let Ok(input) = serde_json::from_slice::<Value>(bytes) else {
        return Value::Null;
    };
    let event = field(&input["event"]["type"]);
    if event == "labels" {
        return json!(LAYOUT_LABELS);
    }
    let labels = &input["labels"];
    let label = |index: usize| {
        let key = LAYOUT_LABELS[index];
        escape_markup(labels[key].as_str().unwrap_or(key))
    };
    let mut html = format!(
        r#"<section class="panel weight-layout"><h2>{}</h2><p>{}</p><dl>"#,
        label(0),
        label(1)
    );
    for (source, id, path) in [
        (
            "Hugging Face",
            "hf://org/repo",
            "export/hf/org/repo/current/<file>",
        ),
        (
            "ModelScope",
            "ms://org/repo",
            "export/ms/org/repo/current/<file>",
        ),
        (
            "Ollama",
            "ollama://model:tag",
            "ollama/models/manifests/<registry>/<namespace>/<model>/<tag>\nollama/models/blobs/<digest>",
        ),
    ] {
        write!(
            html,
            "<div><dt>{source} <code>{id}</code></dt><dd><code>{}</code></dd></div>",
            escape_markup(path)
        )
        .unwrap();
    }
    write!(html,r#"</dl><p>{}</p><h3>{}</h3><ol><li>{}</li><li>{} <code>GET /backend-deployments/{{id}}/model-hub</code></li><li>{}<br><code>GET /backend-deployments/{{id}}/model-hub/models/{{model_id}}/manifest</code><br><code>/data/weight-transfers/&lt;transfer_id&gt;/&lt;file_id&gt;/&lt;basename&gt;</code></li></ol><h3>{}</h3><p>{}</p><p><code>POST /ollama-nodes/{{id}}/transfers</code><br><code>POST /ollama-nodes/{{id}}/transfers/{{job_id}}/retry</code></p><button class="quiet" type="button" data-action="weightDocs">{}</button></section>"#,
        label(2),label(3),label(4),label(5),label(6),label(7),label(8),label(9)).unwrap();
    let effects = if event == "weightDocs" {
        json!([{"kind":"notify","name":"weightDocs"}])
    } else {
        json!([])
    };
    json!({"state":null,"html":html,"effects":effects})
}

const RETRY: &str = "接口文档暂时无法读取，正在重试。";
const API_DEFAULT: &str = "POST /api/v1/models/pull";

fn rows(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn refresh_guide(state: &mut Value, effects: &mut Vec<Value>) {
    if state["integration_busy"] == true || state["spec_busy"] == true {
        return;
    }
    for (kind, path) in [
        ("integration", "/api/v1/integration"),
        ("spec", "/openapi.json"),
    ] {
        state[format!("{kind}_busy")] = json!(true);
        effects.push(json!({"kind":"request","path":path,"event":{"type":kind}}));
    }
}

pub(crate) fn guide(bytes: &[u8]) -> Value {
    let Ok(input) = serde_json::from_slice::<Value>(bytes) else {
        return Value::Null;
    };
    let event = &input["event"];
    let kind = field(&event["type"]);
    if kind == "labels" {
        return json!(GUIDE_LABELS);
    }
    let mut state = input["state"].clone();
    if state.is_null() {
        state = json!({"host":input["context"]["hostname"],"operation":API_DEFAULT});
    }
    let mut effects = Vec::new();
    match kind {
        "load" | "refresh" => refresh_guide(&mut state, &mut effects),
        "poll"
            if state["integration"].is_null()
                || state["spec"].is_null()
                || state["error"] == true =>
        {
            refresh_guide(&mut state, &mut effects)
        }
        "integration" | "spec" => {
            state[format!("{kind}_busy")] = json!(false);
            if kind == "spec" {
                state["error"] = json!(event["ok"] != true);
            }
            if event["ok"] == true {
                state[kind] = event["value"].clone();
            }
        }
        "host" | "filter" | "operation" => state[kind] = event["value"].clone(),
        "section" => {
            if let Some(target) = event["value"].as_str() {
                effects.push(json!({"kind":"focus","target":target,"event":{"type":"focused"}}));
            }
        }
        _ => {}
    }
    let html = render_guide(&state, &input["labels"], &input["context"]);
    json!({"state":state,"html":html,"effects":effects})
}

fn host_address(state: &Value) -> &str {
    let host = field(&state["host"]);
    if host.is_empty() { "<vos-host>" } else { host }
}

fn metadata_endpoints(html: &mut String, state: &Value, label: impl Fn(&str) -> String) {
    for endpoint in rows(&state["integration"]["endpoints"]) {
        let text = |key| escape_markup(field(&endpoint[key]));
        let port = endpoint["host_port"]
            .as_u64()
            .map_or_else(|| text("host_port"), |value| value.to_string());
        let path = text("path");
        write!(
            html,
            "<tr><td>{}</td><td><code>{}{path}</code></td><td>",
            text("name"),
            text("internal")
        )
        .unwrap();
        let aliases = rows(&endpoint["aliases"]);
        let compatible = rows(&endpoint["compatibility_aliases"]);
        for alias in aliases {
            write!(
                html,
                "<div><code>{}</code></div>",
                escape_markup(field(alias))
            )
            .unwrap();
        }
        for alias in compatible {
            write!(
                html,
                "<div>{}：<code>{}</code></div>",
                label("兼容"),
                escape_markup(field(alias))
            )
            .unwrap();
        }
        if aliases.is_empty() && compatible.is_empty() {
            html.push('—');
        }
        write!(
            html,
            "</td><td><code>http://{}:{port}{path}</code></td><td>{}</td></tr>",
            escape_markup(host_address(state)),
            text("authentication")
        )
        .unwrap();
    }
}

fn expand(value: &Value, spec: &Value, depth: u8) -> Value {
    if depth > 12 {
        return value.clone();
    }
    if let Some(pointer) = value["$ref"]
        .as_str()
        .and_then(|pointer| pointer.strip_prefix('#'))
    {
        return spec
            .pointer(pointer)
            .map_or(Value::Null, |value| expand(value, spec, depth + 1));
    }
    match value {
        Value::Array(values) => json!(
            values
                .iter()
                .map(|value| expand(value, spec, depth + 1))
                .collect::<Vec<_>>()
        ),
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(key, value)| (key.clone(), expand(value, spec, depth + 1)))
                .collect(),
        ),
        _ => value.clone(),
    }
}

fn curl(method: &str, path: &str, operation: &Value, state: &Value) -> String {
    let endpoint = rows(&state["integration"]["endpoints"])
        .iter()
        .find(|endpoint| endpoint["name"] == "Model management");
    let port = endpoint
        .and_then(|endpoint| endpoint["host_port"].as_u64())
        .unwrap_or(36005);
    let host = host_address(state);
    let path = path.replace("{id}", "<task-or-service-id>");
    let query = rows(&operation["parameters"])
        .iter()
        .filter(|value| value["in"] == "query")
        .map(|value| {
            let name = field(&value["name"]);
            format!(
                "{name}={}",
                if name == "source" {
                    "hf"
                } else {
                    "hf%3A%2F%2Forg%2Frepo"
                }
            )
        })
        .collect::<Vec<_>>()
        .join("&");
    let quoted = |value: &str| value.replace('\'', "'\\''");
    let mut url = format!("http://{host}:{port}{path}");
    if !query.is_empty() {
        write!(url, "?{query}").unwrap();
    }
    let mut command = format!("curl -fsS -X {method} '{}'", quoted(&url));
    if let Some(example) = operation["requestBody"]["content"]["application/json"].get("example") {
        write!(
            command,
            " \\\n  -H 'Content-Type: application/json' \\\n  -d '{}'",
            quoted(&example.to_string())
        )
        .unwrap();
    } else if path.ends_with("import-archive") {
        command.push_str(" \\\n  -F source=hf -F model_id=local/my-model -F archive=@model.tar.gz");
    }
    command
}

fn api(html: &mut String, state: &Value, label: impl Fn(&str) -> String) {
    let spec = &state["spec"];
    let filter = field(&state["filter"]).to_lowercase();
    let operations = spec["paths"]
        .as_object()
        .into_iter()
        .flatten()
        .flat_map(|(path, methods)| {
            methods
                .as_object()
                .into_iter()
                .flatten()
                .filter(|(method, _)| {
                    matches!(
                        method.as_str(),
                        "get" | "post" | "put" | "delete" | "patch" | "head" | "options"
                    )
                })
                .map(move |(method, operation)| {
                    (method.to_ascii_uppercase(), path.as_str(), operation)
                })
        })
        .collect::<Vec<_>>();
    let selected = field(&state["operation"]);
    let selected_operation = operations
        .iter()
        .find(|(method, path, _)| format!("{method} {path}") == selected)
        .or_else(|| operations.first());
    write!(html,r#"<input data-action="filter" data-event="input" data-focus="hub-api-filter" placeholder="{}" value="{}"><div class="hub-api-layout"><div data-scroll="hub-api-list">"#,
        label("搜索接口"),escape_markup(field(&state["filter"]))).unwrap();
    for (method, path, operation) in &operations {
        if !format!("{path} {}", field(&operation["summary"]))
            .to_lowercase()
            .contains(&filter)
        {
            continue;
        }
        let key = format!("{method} {path}");
        let current = if key == selected {
            " class=\"current\""
        } else {
            ""
        };
        write!(html,r#"<button type="button" data-action="operation" data-focus="{}" data-value="{}"{current}><b>{method}</b> {}</button>"#,
            escape_markup(&key),escape_markup(&key),escape_markup(path)).unwrap();
    }
    html.push_str("</div>");
    if let Some((method, path, operation)) = selected_operation {
        let json = |value: &Value| escape_markup(&serde_json::to_string_pretty(value).unwrap());
        write!(html,r#"<section><h4>{}</h4><p><code>{method} {}</code></p><pre>{}</pre><h4>{}</h4><pre>{}</pre><h4>{}</h4><pre>{}</pre><h4>{}</h4><pre>{}</pre></section>"#,
            escape_markup(field(&operation["summary"])),escape_markup(path),escape_markup(&curl(method,path,operation,state)),
            label("参数"),operation.get("parameters").map_or_else(String::new,json),
            label("请求"),json(&operation.get("requestBody").map_or_else(||serde_json::json!({}),|value|expand(value,spec,0))),
            label("响应"),json(&expand(&operation["responses"],spec,0))).unwrap();
    }
    html.push_str("</div>");
}

const DOWNLOAD_EXAMPLE: &str = r###"BASE=http://v-scheduler-node-backend:6005
# External caller: BASE=http://<vos-host>:36005
curl -fsS --get "$BASE/api/v1/models/repository-files" \
  --data-urlencode source=hf --data-urlencode model_id=org/repo
curl -fsS -X POST "$BASE/api/v1/models/pull" \
  -H 'Content-Type: application/json' \
  -d '{"source":"hf","model_id":"hf://org/repo","files":["config.json","weights/model-Q4_K_M.gguf"]}'
# Save the returned task_id; poll until READY or FAILED.
curl -fsS "$BASE/api/v1/tasks/detail/<task_id>"
curl -fsS --get "$BASE/api/v1/models/files" \
  --data-urlencode model_id=hf://org/repo
# Add another quantization while retaining existing files:
curl -fsS -X POST "$BASE/api/v1/models/pull" \
  -H 'Content-Type: application/json' \
  -d '{"source":"hf","model_id":"hf://org/repo","files":["weights/model-Q8_0.gguf"],"append":true}'
curl -fsS -X POST "$BASE/api/v1/tasks/<task_id>/cancel"
curl -fsS -X POST "$BASE/api/v1/tasks/<task_id>/retry""###;

const PYTHON_EXAMPLE: &str = r###"import json, time
from urllib.request import Request, urlopen
BASE = "http://v-scheduler:6005"
def request(path, body=None):
    data = None if body is None else json.dumps(body).encode()
    req = Request(BASE + path, data=data,
                  headers={"Content-Type": "application/json"})
    with urlopen(req, timeout=60) as response:
        return json.load(response)
created = request("/api/v1/models/pull", {
    "source": "hf", "model_id": "hf://org/repo",
    "files": ["config.json", "weights/model-Q4_K_M.gguf"]})
deadline = time.monotonic() + 7200
while time.monotonic() < deadline:
    task = request("/api/v1/tasks/detail/" + created["task_id"])
    if task["phase"] == "FAILED":
        raise RuntimeError(task.get("error_msg"))
    if task["phase"] == "READY":
        break
    time.sleep(2)
else:
    raise TimeoutError("Client wait timed out; server task continues")
print(request("/api/v1/models/files?model_id=hf%3A%2F%2Forg%2Frepo"))"###;

const LAYOUT: &str = r###"<shared directory>/
├── ollama/models/{blobs,manifests}/
├── export/hf/<org>/<repo>/snapshots/<revision>/
├── export/hf/<org>/<repo>/current -> snapshots/<revision>
├── export/ms/<org>/<repo>/current -> snapshots/<revision>
├── registry/{models,aliases,containers,inference_services}.json
└── shared/{tasks,tmp,locks}/

# Other VOS apps mount the SAME installer-selected path read-only:
volumes:
  - ${MODEL_HUB_SHARED_MODELS_PATH}:/modelhub:ro
# Example inference model path:
/modelhub/export/hf/org/repo/current/weights/model-Q4_K_M.gguf"###;

const REGISTRATION: &str = r###"curl -fsS -X POST http://v-scheduler:6005/api/v1/inference-services/register \
 -H 'Content-Type: application/json' \
 -d '{"service_id":"vllm-qwen","name":"vLLM Qwen","kind":"openai_compatible","base_url":"http://vllm:8000","gateway_url":"http://vllm:8000","role":"generate","api_contract":{"health_path":"/health","models_path":"/v1/models","running_models_path":"/v1/models","metrics_path":"/management/metrics","start_model_path":"/management/start","stop_model_path":"/management/stop","model_action_status_path":"/management/action-status"}}'
# Custom paths above are an example contract; provide paths implemented by your backend.
# Start/stop POST: {model, mode?, keep_alive?}. Status GET appends model/action.
# Plain vLLM does not supply model lifecycle endpoints by default."###;

const GUIDE_LABELS: &[&str] = &[
    RETRY,
    "兼容",
    "搜索接口",
    "参数",
    "请求",
    "响应",
    "重试读取",
    "精确文件列表；null 表示整仓或历史未知范围",
    "仅用于 HF/MS 已有模型，必须提供非空 files",
    "允许更新已有 READY 模型",
    "失败或取消原因",
    "模型管理接入指南 / API",
    "调用入口与认证边界",
    "选择下载与追加文件",
    "模型路径与应用挂载",
    "推理服务",
    "API 文档",
    "VOS 宿主机地址",
    "Docker DNS 地址用于同一 vos_default 网络内的应用；外部调用使用宿主机地址与映射端口。",
    "网关与调度使用 v-scheduler，模型管理使用 v-scheduler-node-backend。三个 Ollama 进程共用 v-scheduler-ollama 别名，通过端口区分。旧角色别名由节点后端按 HTTP Host 转发。",
    "用途",
    "正式 host alias : 内部端口",
    "兼容别名",
    "宿主机地址 : 映射端口",
    "认证",
    "模型管理 API 保持 Model Hub 原有匿名调用契约；VOS HTTPS 不等同于 API 身份认证。管理端口应限定在受控网络。调度 API 与统一推理 API 继续使用各自的身份校验。",
    "VOS 页面内的模型管理入口：",
    "先查询仓库文件列表，再传入精确相对路径。省略 files 下载整仓；append=true 补下载已有模型，保留旧文件。选择范围不支持通配符、绝对路径或上级目录。",
    "字段",
    "类型",
    "含义与约束",
    "READY 仅表示所选范围完成，不表示整仓齐全或推理所需依赖齐备。下载失败与取消保留旧模型；重试保留原选择范围并复用可续传数据。删除任务记录不会删除模型。",
    "调用方 Python 完整示例：创建任务并等待完成",
    "首次下载失败时，可在「权重管理」删除该模型的卡片。使用 DELETE /api/v1/models?model_id=… 删除。若还没有导出文件，freed_bytes 为 0，下载记录仍可查看。",
    "安装时选择原 Model Hub 的共享目录即可接管，无需重新下载。保留目录中的注册表和文件；原应用与新版可共存，请避免同时下载、更新或删除同一模型。",
    "在「权重管理 → 本地模型」中，HF/MS 支持手动拷入 export/{hf|ms}/组织/仓库/current，也可将 current 设为指向仓库内 snapshots/版本 的相对软链接。复制期间保留 .incomplete 标记，完成后移除并点击「同步磁盘」，或等待约 60 秒。卡片与「查看文件」按当前版本可见文件的字节数统计，忽略缓存、临时文件和越界链接。空目录不会就绪。首次切换版本时，原实体目录保存在同级 .manual-<UUID>，文件系统不支持原子交换时保留原目录并报错。",
    "POST /api/v1/models/sync 无请求体，重新核算已登记的 HF/MS 模型大小。目录缺失、为空或 current 链接失效时，同步会保留 HF/MS 记录并标为 failed，大小归零。用 GET /api/v1/models?status=all 可查看，默认就绪列表不再返回该模型。恢复原路径和有效文件后再次同步会自动恢复就绪，不会自动改用旧快照。synced、hf_added、ms_added、ollama_added 仅计新增模型。GET /api/v1/models 的 size 与 GET /api/v1/models/files?model_id=ms%3A%2F%2Forg%2Frepo 的 total_size 均以字节为单位。接口字段和权限不变。",
    "外部下载工具写入 snapshots 目录，下载期间保留 .incomplete / .tmp 标记；完成后才切换 current。应用每 60 秒扫描一次，也可调用 models/sync。不要把未完成版本暴露为 current。旧 HF/MS 缓存会原地识别，原文件不搬迁。",
    "试聊统一使用 V-Scheduler 已有试聊页面。Router 直接接入三个内置 Ollama，上游命名 v-scheduler/ollama-qa、v-scheduler/ollama-embedding、v-scheduler/ollama-rerank，无需通过模型管理发现。",
    "三个内置 Ollama 后端自动纳入调度，可直接试聊，无需逐个批准模型。资源忙时统一调用等待计算资源。",
    "三个内置 Ollama 实例分别处理聊天、向量和重排，共享模型文件，各自配置并行数和上下文。安装默认关闭三个预热开关。通过卡片查看已下载/运行模型、内存、槽位、prefill/decode 和速度，启动或停止模型。",
    "对话、向量、重排的原生端口依次为 11434、11435、11436，推理和指标端口依次为 11535、11536、11537。外部客户端使用表中对应的宿主机端口。统一调用使用 V-Scheduler 网关执行调度准入。",
    "从「模型与上游」点不可用后端旁的「查看后端」，可直达对应推理服务。核对状态后自行决定是否启动。Ollama 模型未预热也可在调用时按需加载。",
    "在「权重管理 → 推理服务」中，管理员可为内置对话、向量和重排实例分别设置「自动预热」。开关默认沿用安装设置，修改后会保留。开启时按调度预算预热配置的模型标签，缺少权重时先下载。关闭后不再开始新的预热，当前请求自然结束。预热完成后仍按模型空闲保留策略卸载。需要排查时看卡片的预热状态。",
    "外部 Ollama、OpenAI 兼容或自定义推理服务通过注册接口接入。非 Ollama 服务必须提供实际实现的管理路径；操作返回 accepted 与 confirmed，只有状态确认后才显示完成。",
    "错误处理与网络配置",
    "400 表示请求无效，404 表示记录不存在，409 表示状态冲突或上游/存储不可用。取消另一个应用拥有的下载应在原应用完成。HF 镜像开关默认关闭；开启后使用安装参数 HF_ENDPOINT。私有仓库令牌由服务环境提供，不能放入 URL 或 API 文档。",
];

fn render_guide(state: &Value, labels: &Value, context: &Value) -> String {
    let label = |key: &str| escape_markup(labels[key].as_str().unwrap_or(key));
    let mut html = String::new();
    let mut endpoint_html = String::new();
    metadata_endpoints(&mut endpoint_html, state, label);
    let mut api_html = String::new();
    api(&mut api_html, state, label);
    let mut field_html = String::new();
    for (name, kind, explanation) in [
        (
            "model_id",
            "string",
            "ollama://name:tag / hf://org/repo / ms://org/repo",
        ),
        ("source", "enum", "ollama / hf / ms"),
        (
            "files",
            "string[] | null",
            "精确文件列表；null 表示整仓或历史未知范围",
        ),
        (
            "append",
            "boolean",
            "仅用于 HF/MS 已有模型，必须提供非空 files",
        ),
        ("force", "boolean", "允许更新已有 READY 模型"),
        ("progress", "number", "0 .. 1"),
        ("speed / eta", "number | null", "bytes/s · seconds"),
        (
            "phase",
            "enum",
            "PENDING / DOWNLOADING / VERIFYING / READY / FAILED",
        ),
        ("error_msg", "string | null", "失败或取消原因"),
    ] {
        write!(
            field_html,
            "<tr><td><code>{name}</code></td><td>{kind}</td><td>{}</td></tr>",
            label(explanation)
        )
        .unwrap();
    }
    let retry = if state["error"] == true {
        let disabled = if state["integration_busy"] == true || state["spec_busy"] == true {
            " disabled"
        } else {
            ""
        };
        format!(
            r#"<p role="status">{} <button type="button" data-action="refresh" data-focus="hub-retry"{disabled}>{}</button></p>"#,
            label(RETRY),
            label("重试读取")
        )
    } else {
        String::new()
    };
    html.push_str(r###"<article class="hub-guide panel">"###);
    write!(
        html,
        r###"<h2>{}</h2>{}"###,
        label("模型管理接入指南 / API"),
        retry
    )
    .unwrap();
    write!(html, r###"<nav><a href="#hub-endpoints" data-action="section" data-value="hub-endpoints">{}</a><a href="#hub-download" data-action="section" data-value="hub-download">{}</a><a href="#hub-storage" data-action="section" data-value="hub-storage">{}</a><a href="#hub-runtime" data-action="section" data-value="hub-runtime">{}</a><a href="#hub-api" data-action="section" data-value="hub-api">{}</a></nav>"###,
        label("调用入口与认证边界"),
        label("选择下载与追加文件"),
        label("模型路径与应用挂载"),
        label("推理服务"),
        label("API 文档")).unwrap();
    write!(
        html,
        r###"<h3 id="hub-endpoints" tabindex="-1">{}</h3>"###,
        label("调用入口与认证边界")
    )
    .unwrap();
    write!(html, r###"<label>{} <input data-action="host" data-event="input" data-focus="hub-host" placeholder="&lt;vos-host&gt;" value="{}"></label>"###,
        label("VOS 宿主机地址"),
        escape_markup(field(&state["host"]))).unwrap();
    write!(
        html,
        r###"<p>{}</p>"###,
        label(
            "Docker DNS 地址用于同一 vos_default 网络内的应用；外部调用使用宿主机地址与映射端口。"
        )
    )
    .unwrap();
    write!(html, r###"<p>{}</p>"###,
        label("网关与调度使用 v-scheduler，模型管理使用 v-scheduler-node-backend。三个 Ollama 进程共用 v-scheduler-ollama 别名，通过端口区分。旧角色别名由节点后端按 HTTP Host 转发。")).unwrap();
    write!(html, r###"<div class="table-wrap"><table><thead><tr><th>{}</th><th>{}</th><th>{}</th><th>{}</th><th>{}</th></tr></thead><tbody>{}</tbody></table></div>"###,
        label("用途"),
        label("正式 host alias : 内部端口"),
        label("兼容别名"),
        label("宿主机地址 : 映射端口"),
        label("认证"),
        endpoint_html).unwrap();
    write!(html, r###"<p>{}</p>"###,
        label("模型管理 API 保持 Model Hub 原有匿名调用契约；VOS HTTPS 不等同于 API 身份认证。管理端口应限定在受控网络。调度 API 与统一推理 API 继续使用各自的身份校验。")).unwrap();
    write!(html, r###"<p>{}<code>/app/com.ictrek.v-scheduler/model-hub/api/v1</code> · <a href="{}" target="_blank" rel="noopener">OpenAPI JSON</a></p>"###,
        label("VOS 页面内的模型管理入口："),
        escape_markup(&format!("{}/openapi.json",field(&context["base"])))).unwrap();
    write!(html, r###"<h3 id="hub-download" tabindex="-1">{}</h3><p>{}</p><pre>{}</pre>"###,
        label("选择下载与追加文件"),
        label("先查询仓库文件列表，再传入精确相对路径。省略 files 下载整仓；append=true 补下载已有模型，保留旧文件。选择范围不支持通配符、绝对路径或上级目录。"),
        escape_markup(DOWNLOAD_EXAMPLE)).unwrap();
    write!(html, r###"<table><thead><tr><th>{}</th><th>{}</th><th>{}</th></tr></thead><tbody>{}</tbody></table>"###,
        label("字段"),
        label("类型"),
        label("含义与约束"),
        field_html).unwrap();
    write!(html, r###"<p>{}</p><details><summary>{}</summary><pre>{}</pre></details>"###,
        label("READY 仅表示所选范围完成，不表示整仓齐全或推理所需依赖齐备。下载失败与取消保留旧模型；重试保留原选择范围并复用可续传数据。删除任务记录不会删除模型。"),
        label("调用方 Python 完整示例：创建任务并等待完成"),
        escape_markup(PYTHON_EXAMPLE)).unwrap();
    write!(html, r###"<p>{}</p>"###,
        label("首次下载失败时，可在「权重管理」删除该模型的卡片。使用 DELETE /api/v1/models?model_id=… 删除。若还没有导出文件，freed_bytes 为 0，下载记录仍可查看。")).unwrap();
    write!(html, r###"<h3 id="hub-storage" tabindex="-1">{}</h3><p>{}</p><p><code>{}</code> → <code>/data</code> · hint <code>[com.ictrek.model.storage]</code></p><pre>{}</pre>"###,
        label("模型路径与应用挂载"),
        label("安装时选择原 Model Hub 的共享目录即可接管，无需重新下载。保留目录中的注册表和文件；原应用与新版可共存，请避免同时下载、更新或删除同一模型。"),
        escape_markup(state["integration"]["shared_path"].as_str().unwrap_or("/data/vos_workspace/model_hub")),
        escape_markup(LAYOUT)).unwrap();
    write!(html, r###"<p>{}</p>"###,
        label("在「权重管理 → 本地模型」中，HF/MS 支持手动拷入 export/{hf|ms}/组织/仓库/current，也可将 current 设为指向仓库内 snapshots/版本 的相对软链接。复制期间保留 .incomplete 标记，完成后移除并点击「同步磁盘」，或等待约 60 秒。卡片与「查看文件」按当前版本可见文件的字节数统计，忽略缓存、临时文件和越界链接。空目录不会就绪。首次切换版本时，原实体目录保存在同级 .manual-<UUID>，文件系统不支持原子交换时保留原目录并报错。")).unwrap();
    write!(html, r###"<p>{}</p>"###,
        label("POST /api/v1/models/sync 无请求体，重新核算已登记的 HF/MS 模型大小。目录缺失、为空或 current 链接失效时，同步会保留 HF/MS 记录并标为 failed，大小归零。用 GET /api/v1/models?status=all 可查看，默认就绪列表不再返回该模型。恢复原路径和有效文件后再次同步会自动恢复就绪，不会自动改用旧快照。synced、hf_added、ms_added、ollama_added 仅计新增模型。GET /api/v1/models 的 size 与 GET /api/v1/models/files?model_id=ms%3A%2F%2Forg%2Frepo 的 total_size 均以字节为单位。接口字段和权限不变。")).unwrap();
    write!(html, r###"<p>{}</p>"###,
        label("外部下载工具写入 snapshots 目录，下载期间保留 .incomplete / .tmp 标记；完成后才切换 current。应用每 60 秒扫描一次，也可调用 models/sync。不要把未完成版本暴露为 current。旧 HF/MS 缓存会原地识别，原文件不搬迁。")).unwrap();
    write!(html, r###"<p>{}</p>"###,
        label("试聊统一使用 V-Scheduler 已有试聊页面。Router 直接接入三个内置 Ollama，上游命名 v-scheduler/ollama-qa、v-scheduler/ollama-embedding、v-scheduler/ollama-rerank，无需通过模型管理发现。")).unwrap();
    write!(html, r###"<p>{}</p>"###,
        label("三个内置 Ollama 后端自动纳入调度，可直接试聊，无需逐个批准模型。资源忙时统一调用等待计算资源。")).unwrap();
    write!(html, r###"<h3 id="hub-runtime" tabindex="-1">{}</h3><p>{}</p><p>{}</p><pre>POST http://v-scheduler-ollama:11535/v1/chat/completions"###,
        label("推理服务"),
        label("三个内置 Ollama 实例分别处理聊天、向量和重排，共享模型文件，各自配置并行数和上下文。安装默认关闭三个预热开关。通过卡片查看已下载/运行模型、内存、槽位、prefill/decode 和速度，启动或停止模型。"),
        label("对话、向量、重排的原生端口依次为 11434、11435、11436，推理和指标端口依次为 11535、11536、11537。外部客户端使用表中对应的宿主机端口。统一调用使用 V-Scheduler 网关执行调度准入。")).unwrap();
    html.push_str("\nPOST http://v-scheduler-ollama:11536/v1/embeddings\nPOST http://v-scheduler-ollama:11537/v1/rerank</pre>");
    write!(html, r###"<p>{}</p>"###,
        label("从「模型与上游」点不可用后端旁的「查看后端」，可直达对应推理服务。核对状态后自行决定是否启动。Ollama 模型未预热也可在调用时按需加载。")).unwrap();
    write!(html, r###"<p>{}</p><p><code>GET /api/v1/ollama-preload · PUT /api/v1/ollama-preload</code></p>"###,
        label("在「权重管理 → 推理服务」中，管理员可为内置对话、向量和重排实例分别设置「自动预热」。开关默认沿用安装设置，修改后会保留。开启时按调度预算预热配置的模型标签，缺少权重时先下载。关闭后不再开始新的预热，当前请求自然结束。预热完成后仍按模型空闲保留策略卸载。需要排查时看卡片的预热状态。")).unwrap();
    write!(html, r###"<p>{}</p><pre>{}</pre>"###,
        label("外部 Ollama、OpenAI 兼容或自定义推理服务通过注册接口接入。非 Ollama 服务必须提供实际实现的管理路径；操作返回 accepted 与 confirmed，只有状态确认后才显示完成。"),
        escape_markup(REGISTRATION)).unwrap();
    write!(html, r###"<h3>{}</h3><p>{}</p>"###,
        label("错误处理与网络配置"),
        label("400 表示请求无效，404 表示记录不存在，409 表示状态冲突或上游/存储不可用。取消另一个应用拥有的下载应在原应用完成。HF 镜像开关默认关闭；开启后使用安装参数 HF_ENDPOINT。私有仓库令牌由服务环境提供，不能放入 URL 或 API 文档。")).unwrap();
    write!(
        html,
        r###"<h3 id="hub-api" tabindex="-1">{}</h3>{}"###,
        label("API 文档"),
        api_html
    )
    .unwrap();
    html.push_str(r###"</article>"###);
    html
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_endpoint_urls_filters_and_schema_reference_structure() {
        let state = json!({"host":"local-host","filter":"register","operation":"POST /api/v1/inference-services/register",
        "integration":{"endpoints":[{"name":"Model management","internal":"http://v-scheduler-node-backend:6005",
            "path":"/api/v1","host_port":36005,"compatibility_aliases":["legacy"]}]},
        "spec":{"components":{"schemas":{"Target":{"type":"string"}}},"paths":{
            "/api/v1/inference-services/register":{"post":{"summary":"<Register>",
                "requestBody":{"content":{"application/json":{"example":{"name":"Team's model"},
                  "schema":{"$ref":"#/components/schemas/Target"}}}},"responses":{"200":{"description":"ready"}}}},
            "/api/v1/health":{"get":{"summary":"Probe health","responses":{}}}
        }}});
        let html = render_guide(&state, &json!({}), &json!({"base":"/model-hub"}));
        for expected in [
            "http://local-host:36005/api/v1",
            "/model-hub/openapi.json",
            "&lt;Register&gt;",
            "Team&#39;\\&#39;&#39;s model",
            "&quot;type&quot;: &quot;string&quot;",
            "\nPOST http://v-scheduler-ollama:11536/v1/embeddings",
        ] {
            assert!(html.contains(expected), "{expected}");
        }
        assert!(!html.contains(" data-value=\"GET /api/v1/health\""));
    }
}

const TABS: &[(&str, &str)] = &[
    ("models", "本地模型"),
    ("pull", "拉取模型"),
    ("import", "压缩包导入"),
    ("tasks", "下载任务"),
    ("runtime", "推理服务"),
    ("lifecycle", "模型接入状态"),
    ("references", "别名与引用"),
    ("layout", "路径与应用接入"),
];

pub(crate) fn tabs(bytes: &[u8]) -> Value {
    let Ok(input) = serde_json::from_slice::<Value>(bytes) else {
        return Value::Null;
    };
    let event = &input["event"];
    if event["type"] == "labels" {
        return json!(
            std::iter::once("模型管理")
                .chain(TABS.iter().map(|(_, label)| *label))
                .collect::<Vec<_>>()
        );
    }
    let labels = &input["labels"];
    let label = |key: &str| escape_markup(labels[key].as_str().unwrap_or(key));
    let current = &input["context"]["tab"];
    let mut html = format!(
        r#"<nav class="hub-tabs" aria-label="{}">"#,
        label("模型管理")
    );
    let mut effects = Vec::new();
    for (tab, title) in TABS {
        let active = if current == *tab { "current" } else { "" };
        write!(html,r#"<button class="{active}" type="button" data-action="tab" data-focus="{tab}" data-value="{tab}">{}</button>"#,label(title)).unwrap();
        if event["type"] == "tab" && event["value"] == *tab {
            effects.push(json!({"kind":"notify","name":"tab","value":tab}));
        }
    }
    html.push_str("</nav>");
    json!({"html":html,"state":null,"effects":effects})
}
