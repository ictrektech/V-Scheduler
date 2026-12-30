# API reference / API 完整参考

[统一 OCR 接入与调用 / Unified OCR setup and invocation](ocr.md)

应用开发者可按[应用内接入流程](application-backend-deployment.md#应用内接入流程--application-owned-integration)从自己的应用完成节点选择、后端部署、权重校验、模型登记与指定节点执行。

VOS 管理员在「权重管理 → 模型接入状态」可查看权重进度、服务状态和执行位置。内置 Ollama 显示本机 VOS，外部服务显示网关连接的上游主机。若上游使用代理，其后的物理节点无法确认。远程权重标为由上游管理。在「模型与上游」选择模型并点「测试」，发送试聊请求后返回状态页查看实际选中的上游、结果和时间。失败可在试聊中查看可达性、网络、鉴权、模型未加载或超时等原因。同一登录身份在当前浏览器刷新后仍能看到每个模型与上游的最近结果。浏览器清除站点数据或禁用本地存储时，刷新后可能无法恢复。

GET /api/v1/model-lifecycle 需要 VOS 管理员。download 为 null 或包含 phase 和 0–1 的 progress；model_running 为布尔值或 null；upstream_models 中 weight_source 为 upstream 或 unlinked。POST /api/v1/upstreams/probe 返回可选的 diagnosis 和 test_diagnosis，包含 code 和 reachability（reachable、unreachable、unknown）。试聊通过正常 /v1 接口调用。 界面使用既有 GET /api/v1/upstreams 的 id、source 和 base_url，仅从地址显示主机与端口；使用 GET /api/v1/auth/me 的 auth_method 和 identity.sub 隔离当前浏览器中的试聊结果。最多保留 200 个模型与上游的最近状态、时间和主机，试聊内容不写入存储。API 契约无变化。

This index is generated from the shipped OpenAPI documents. Each operation links to the complete request, response and authentication contract. In the app, open **API Documentation → Model & Gateway API / Scheduler Management API / Model Management API** and search by path. The Application Integration tab explains the end-to-end workflow.

本索引来自随镜像交付的 OpenAPI。每个接口链接到完整的请求、响应及鉴权契约。应用内进入 **API 文档 → 模型与网关 API / 调度管理 API / 模型管理 API**，可按路径搜索；「应用接入」提供完整流程。

VOS 管理员可从左侧导航打开「推理部署」。列表和详情在 V-Scheduler 工作区切换。存储集群在独立的 VOS 集群管理应用中操作。以下 `/inference/runtime/`、`/inference/migration/` 和 `/cluster/runtime/` API 契约保持一致。

VOS administrators can open **Inference deployments** from the sidebar. Lists and details open in the V-Scheduler workspace. Manage storage clusters in the standalone VOS Cluster Manager app. The existing `/inference/runtime/`, `/inference/migration/`, and `/cluster/runtime/` API contracts apply.

[本机节点、部署文件覆盖和电源 API / Local node, file overrides and power API](inference-migration.md#modelinfer-本机节点部署文件和电源--local-nodes-deployment-files-and-power)

- [Authentication, visibility and keys / 身份、可见范围与 Key](#identity)
- [Registration and direct admission / 注册与直接放行](#registration)
- [Gateway API / 网关接口](#gateway)
- [Controller API / 调度接口](#controller)
- [Weights API / 权重管理接口](#weights)
- [Errors / 错误处理](#errors)

## Image Registry client download / 镜像仓库客户端下载

| Method | Path | Contract |
|---|---|---|
| GET | `/image-hub/image-hub.sh` | Public bootstrap script / 公开的客户端引导脚本 |

Use the download command in **Image Registry → Access guide**. The same-origin VOS path is `/app/com.ictrek.v-scheduler/image-hub/image-hub.sh`. The direct controller serves the path in the table. The request accepts no parameters or body and requires no access key. The application uses the request host and the VOS proxy's forwarded scheme, host, and prefix to render the download base. Only HTTP and HTTPS origins are accepted. Missing or invalid origin details leave the base unset. The response is a UTF-8 Shell script with `Content-Type: text/x-shellscript; charset=utf-8` and `Cache-Control: no-store`. A disabled Image Registry or missing script returns HTTP 404. The script selects the Linux or macOS binary for the caller's architecture and verifies its SHA-256 checksum before executing it. Registry operations still use their own credentials.

在「镜像仓库 → 接入指引」复制下载命令。VOS 同源路径为 `/app/com.ictrek.v-scheduler/image-hub/image-hub.sh`，直连控制器时使用表中的路径。请求无参数、无请求体，也无需访问 Key。应用依据请求主机及 VOS 代理转发的协议、主机和前缀生成下载地址，支持 HTTP 和 HTTPS，来源无效或缺失时不生成下载地址。成功响应为 UTF-8 Shell 脚本，带 `Content-Type: text/x-shellscript; charset=utf-8` 与 `Cache-Control: no-store`。镜像仓库停用或脚本缺失时返回 HTTP 404。引导脚本按系统和架构选择 Linux 或 macOS 客户端，执行前校验 SHA-256。镜像操作仍使用仓库自身的凭据。

<a id="identity"></a>
## PGV 初始化状态

在 VOS 中打开 V-Scheduler，首次配置由已启用的 VOS 系统管理员触发。页面轮询读取状态，配置请求失败后可按提示重试。正常重启复用现有数据库；旧实例缺库或账号无效时，先恢复原数据库或纠正连接配置。

在网关的 `/scheduler/api/v1` 或 VOS 同源的 `/api/com.ictrek.v-scheduler/scheduler/api/v1` 后附加 `/setup`。无请求参数。GET 无需凭据，HTTP 200 的 JSON 返回 `code: "OK"` 与 `data`，其中 `ready` 和 `database_ready` 是布尔值，`version` 是版本字符串，未就绪时可带 `error_code`（`TEMPORARILY_UNAVAILABLE` 或 `SCHEDULER_DATABASE_RECOVERY_REQUIRED`）。未就绪且无错误码时表示可初始化。POST 使用 `Authorization: Bearer <VOS 管理员令牌>`，可发送空 JSON 对象，仅初始化阶段可用。200 返回 `{"code":"OK","data":{"ready":true}}` 表示建库阶段成功，继续 GET 等待控制器就绪。401、403 或身份服务不可用的 503 返回 `VOS_ADMIN_REQUIRED`。建库失败返回 503 `PGV_SETUP_UNAVAILABLE`，管理员凭据不匹配返回 503 `PGV_CREDENTIAL_REQUIRED`，需要一次性交接。正常运行时 POST 返回 405。等待控制器时 POST 返回 405，客户端应读 GET 状态。

## Authentication and permissions / 身份与权限

Use `http://v-scheduler:8080` inside VOS or `http://<vos-host>:22888` externally (actual host port is configurable). OpenAI uses `Authorization: Bearer $KEY`; Anthropic accepts `x-api-key: $KEY`. `$KEY` may be an authorized VOS user token, personal inference key or model-scoped key. Public models accept no key or any key; invalid keys grant public-only access. Private models require an authorized identity. Provider `api_key` is never the caller's V-Scheduler access key.

VOS 内使用 `http://v-scheduler:8080`，外部使用 `http://<vos-host>:22888`（以实际安装映射为准）。OpenAI 使用 Bearer，Anthropic 支持 x-api-key。可使用 VOS token、个人推理 Key 或模型 Key；公开模型可不带或任意填写 Key，无效 Key 只获得匿名公开权限。上游厂商 api_key 仅供访问上游。

Inference keys grant model discovery and inference only. Creating/revoking keys, managing upstreams and changing model settings require the appropriate VOS owner/admin identity. Scheduler policies, model-level direct routing and Auto configuration require administrator authority. Controller app/worker tokens have their own scopes. Port 6005 weight management does not add independent API authentication: restrict it to a trusted management network; a gateway inference key does not protect this port.

推理 Key 只能发现和调用模型，不能管理配置或签发 Key。模型与上游修改需 VOS 所有者或管理员；注册调度策略、模型级放行和 Auto 配置需管理员。调度器应用/worker 凭据单独限权。6005 权重管理端口无独立 API 鉴权，须限制在可信网络，不能用推理 Key 保护它。

<a id="registration"></a>
## Registration modes / 注册调度模式

Registration is model discovery, not resource approval. POST `/api/v1/registrations` accepts an administrator-only `scheduler` policy:

| mode | Behavior / 行为 |
| --- | --- |
| omitted / 省略 | Managed resource admission; requires a valid approved resource binding / 受管准入，须有获批资源绑定 |
| `direct` | Same setting as upstream routing.direct: bypass permits, budgets, routing concurrency and breaker checks / 与上游 routing.direct 同一设置，跳过许可、预算、路由并发及熔断 |
| `cloud` | Declare remote cloud compute; no local resource reservation / 声明远程云计算，不占本地预约 |
| `permit` | Approved executor_id + completion=synchronous and matching model budget / 已批准执行器、同步完成与模型预算 |
| `delegated` | Application owns asynchronous completion and confirmed stopping / 应用负责异步完成与确认停止 |

```sh
GATEWAY=http://v-scheduler:8080
curl -fsS "$GATEWAY/api/v1/registrations" -H "Authorization: Bearer $VOS_TOKEN" -H 'Content-Type: application/json' -d '{"service_id":"my-infer","base_url":"http://my-infer:8000/v1","protocol":"chat_completions","visibility":"private","models":[{"id":"chat-a","capabilities":["chat","completion"],"endpoints":["chat_completions"]}],"scheduler": {"mode": "direct"},"heartbeat_timeout_seconds":90}'
```

Save the same full payload locally as `registration.json`; POST it to `/api/v1/registrations/registered-my-infer/heartbeat` at the returned `heartbeat_after_seconds`. Existing entries only renew health/timeout; a full snapshot restores a missing service after restart. Re-register the same service_id to change metadata, visibility, scheduling or registration keys. `healthy=false` hides a service without releasing active resource reservations. Timeout defaults to 90 seconds, allowed 30–3600; `ttl_seconds` is a compatibility alias.

将完整请求保存为 registration.json，按响应 heartbeat_after_seconds 向心跳接口发送。普通心跳仅续期，完整快照可恢复丢失的注册；修改元数据、权限、调度策略或注册 Key 请重新 POST 相同 service_id。healthy=false 隐藏服务，不释放正在执行的预约。默认超时 90 秒，范围 30–3600 秒。

`PUT /api/v1/upstreams/{id}/routing` is a full routing replacement: `{ "weight":1, "max_inflight":0, "disabled":false, "direct":true }`. Encode the upstream ID as one URL path segment (for example, `v-scheduler%2Follama-qa`). / 将上游 ID 编码为单个 URL 路径段。Registration `scheduler.mode=direct` is normalized into this same `routing.direct` flag; it is an input alias, not a second independent setting. Both bypass resource admission, budgets, routing concurrency and breaker checks. Pause, ownership and protocol capability checks still apply. Normal heartbeats do not overwrite an operator change; explicit re-registration with a scheduler policy is a new configuration change. `PUT /api/v1/model-routing` takes `{ "model_id":"registered-my-infer/chat-a", "direct":true }`; here model_id is **internal upstream_id/native model ID**, not the public catalog ID. Setting false removes only the model override; an upstream-wide direct setting still applies. Use `/api/com.ictrek.v-scheduler/api/v1/model-routing` through VOS. The older `/app/com.ictrek.v-scheduler/api/v1/model-routing` address also routes to this gateway endpoint. / VOS 使用 `/api/com.ictrek.v-scheduler/api/v1/model-routing`，旧的应用路径也转到同一网关接口。 Inference uses the full ID from `/v1/models` and accepts older saved IDs for compatibility.

上游路由 PUT 为完整替换，其 direct 还跳过路由并发和熔断。模型级接口使用内部 upstream_id/原生模型 ID，false 只删除模型覆盖，不会取消上游放行。正常调用仍使用模型目录返回的完整 id。

Managed services enroll/register a node, report heartbeat, request executor resources, obtain node/executor approval, then receive a per-model binding. Query `/workers/{id}/resources` for approved capacity, reservations, resident memory, remaining budget and telemetry; this is not a permit guarantee. Submit tasks or obtain permits before computation, renew while running, and release only after confirmed stop. See [unified integration](application-integration.md) for full JSON examples, priority/queue controls and cancellation.

受管服务完成节点登记、心跳、执行器预算申请与审批，再取得模型绑定。资源查询区分批准容量、预约、驻留、剩余预算及遥测，不保证取得许可。计算前申请任务/许可，运行期间续期，确认停止后释放。完整节点 JSON、优先级排队和停止见统一接入指南。

<a id="gateway"></a>
## Gateway / 模型与网关

Base: `http://v-scheduler:8080`. [Complete OpenAPI](../api/router-openapi-en.json)

V-Voice 已绑定的网关模型在 GET `/api/v1/models` 的 `models[]` 和 GET `/v1/models` 的 `data[]` 返回可选的 `execution_placement`。三个字符串字段分别为 `node_id`（调度节点 ID）、`executor_id`（调度执行器 ID）和 `backend_id`（网关后端 ID，当前为 `app-v-voice`）。调用仍使用模型目录返回的模型 ID。

在「模型与上游」选择自动发现的 ModelInfer 模型，用当前 VOS 管理员会话管理模型 Key。目录受限时会核对活跃账号和当前管理员身份。个人 Key 不从账号选择器继承管理员权限。部署下线后原 Key 保留绑定，不会自动转给新部署。遇到 403 请重新登录并确认角色，遇到 404 请核对上游和模型。

In Models & Upstreams, select a discovered ModelInfer model and manage its keys with a current VOS administrator session. With limited directory access, V-Scheduler checks both the active account and its current administrator role. Personal keys do not inherit administrator privileges from the account selector. Keys stay bound to offline deployments and never move automatically. For 403, sign in again and verify your role. For 404, check the upstream and model.

`GET / POST / PUT / DELETE /api/v1/models/access-key` — 请求与响应格式不变。Request and response formats are unchanged.

| Method | Path | Purpose / 用途 |
| --- | --- | --- |
| GET | `/api/v1/apidoc` | API documentation data |
| GET | `/api/v1/auth-probe` | Authentication diagnostics |
| GET | `/api/v1/auth/me` | Verify caller identity |
| GET | `/api/v1/voice/compute/placements` | List V-Voice execution placements |
| POST | `/api/v1/voice/compute/transcriptions` | Transcribe on a selected V-Voice deployment |
| GET | `/api/v1/models` | Model list with metadata |
| PATCH | `/api/v1/models` | Update model metadata |
| GET | `/api/v1/openapi.json` | OpenAPI 3.1 contract |
| POST | `/api/v1/registrations` | Register or update an inference backend |
| DELETE | `/api/v1/registrations/{id}` | Unregister an inference backend |
| POST | `/api/v1/registrations/{id}/heartbeat` | Renew a registration lease |
| POST | `/api/v1/scenes/detect` | Detect video scenes synchronously |
| GET | `/api/v1/status` | Gateway status |
| GET | `/api/v1/upstreams` | Upstream list |
| POST | `/api/v1/upstreams` | Add a cloud or manual upstream |
| POST | `/api/v1/upstreams/probe` | Probe a cloud/manual upstream |
| DELETE | `/api/v1/upstreams/{id}` | Delete a cloud or manual upstream |
| PUT | `/api/v1/upstreams/{id}` | Update a cloud or manual upstream |
| POST | `/api/v1/upstreams/{id}/refresh` | Refresh upstream models |
| PUT | `/api/v1/upstreams/{id}/routing` | Configure upstream scheduling |
| GET | `/api/v1/usage` | Usage statistics |
| GET | `/api/v1/video-structure/status` | Video structure discovery status |
| POST | `/api/v2/scenes/detect/jobs` | Submit a scene detection job |
| GET | `/api/v2/scenes/detect/jobs/{job_id}` | Query a scene detection job |
| POST | `/api/v2/video/describe/jobs` | Submit a scene description job |
| GET | `/api/v2/video/describe/jobs/{job_id}` | Query a scene description job |
| POST | `/api/v2/video/structure/jobs` | Submit a video structure job |
| DELETE | `/api/v2/video/structure/jobs/{job_id}` | Release a video structure artifact |
| GET | `/api/v2/video/structure/jobs/{job_id}` | Query a video structure job |
| GET | `/api/v2/video/structure/jobs/{job_id}/artifact` | Download a video structure artifact |
| GET | `/healthz` | Health check |
| DELETE | `/v1/assistants` | assistants · pinned upstream forwarding |
| GET | `/v1/assistants` | assistants · pinned upstream forwarding |
| PATCH | `/v1/assistants` | assistants · pinned upstream forwarding |
| POST | `/v1/assistants` | assistants · pinned upstream forwarding |
| DELETE | `/v1/assistants/{resource_path}` | assistants · pinned upstream forwarding |
| GET | `/v1/assistants/{resource_path}` | assistants · pinned upstream forwarding |
| PATCH | `/v1/assistants/{resource_path}` | assistants · pinned upstream forwarding |
| POST | `/v1/assistants/{resource_path}` | assistants · pinned upstream forwarding |
| DELETE | `/v1/audio` | audio · pinned upstream forwarding |
| GET | `/v1/audio` | audio · pinned upstream forwarding |
| PATCH | `/v1/audio` | audio · pinned upstream forwarding |
| POST | `/v1/audio` | audio · pinned upstream forwarding |
| POST | `/v1/audio/music/generations` | Music generation (OpenAI-style extension) |
| GET | `/v1/audio/speakers` | Speaker library |
| POST | `/v1/audio/speakers/identify` | Speaker identification 1:N |
| POST | `/v1/audio/speakers/verify` | Speaker verification 1:1 |
| POST | `/v1/audio/speech` | Text-to-speech |
| POST | `/v1/audio/streaming/transcriptions` | Streaming ASR (HTTP chunked upload) |
| GET | `/v1/audio/streaming/ws` | Streaming ASR (realtime WebSocket) |
| POST | `/v1/audio/transcriptions` | ASR transcription (hotword text, files and boost scores) |
| POST | `/v1/audio/translations` | Audio translation |
| GET | `/v1/audio/voices` | TTS voice list |
| DELETE | `/v1/audio/{resource_path}` | audio · pinned upstream forwarding |
| GET | `/v1/audio/{resource_path}` | audio · pinned upstream forwarding |
| PATCH | `/v1/audio/{resource_path}` | audio · pinned upstream forwarding |
| POST | `/v1/audio/{resource_path}` | audio · pinned upstream forwarding |
| DELETE | `/v1/batches` | batches · pinned upstream forwarding |
| GET | `/v1/batches` | batches · pinned upstream forwarding |
| PATCH | `/v1/batches` | batches · pinned upstream forwarding |
| POST | `/v1/batches` | batches · pinned upstream forwarding |
| DELETE | `/v1/batches/{resource_path}` | batches · pinned upstream forwarding |
| GET | `/v1/batches/{resource_path}` | batches · pinned upstream forwarding |
| PATCH | `/v1/batches/{resource_path}` | batches · pinned upstream forwarding |
| POST | `/v1/batches/{resource_path}` | batches · pinned upstream forwarding |
| DELETE | `/v1/chat/completions` | chat/completions · pinned upstream forwarding |
| GET | `/v1/chat/completions` | chat/completions · pinned upstream forwarding |
| PATCH | `/v1/chat/completions` | chat/completions · pinned upstream forwarding |
| POST | `/v1/chat/completions` | Chat completions (SSE streaming) |
| DELETE | `/v1/chat/completions/{resource_path}` | chat/completions · pinned upstream forwarding |
| GET | `/v1/chat/completions/{resource_path}` | chat/completions · pinned upstream forwarding |
| PATCH | `/v1/chat/completions/{resource_path}` | chat/completions · pinned upstream forwarding |
| POST | `/v1/chat/completions/{resource_path}` | chat/completions · pinned upstream forwarding |
| POST | `/v1/completions` | Text completions |
| DELETE | `/v1/containers` | containers · pinned upstream forwarding |
| GET | `/v1/containers` | containers · pinned upstream forwarding |
| PATCH | `/v1/containers` | containers · pinned upstream forwarding |
| POST | `/v1/containers` | containers · pinned upstream forwarding |
| DELETE | `/v1/containers/{resource_path}` | containers · pinned upstream forwarding |
| GET | `/v1/containers/{resource_path}` | containers · pinned upstream forwarding |
| PATCH | `/v1/containers/{resource_path}` | containers · pinned upstream forwarding |
| POST | `/v1/containers/{resource_path}` | containers · pinned upstream forwarding |
| DELETE | `/v1/conversations` | conversations · pinned upstream forwarding |
| GET | `/v1/conversations` | conversations · pinned upstream forwarding |
| PATCH | `/v1/conversations` | conversations · pinned upstream forwarding |
| POST | `/v1/conversations` | conversations · pinned upstream forwarding |
| DELETE | `/v1/conversations/{resource_path}` | conversations · pinned upstream forwarding |
| GET | `/v1/conversations/{resource_path}` | conversations · pinned upstream forwarding |
| PATCH | `/v1/conversations/{resource_path}` | conversations · pinned upstream forwarding |
| POST | `/v1/conversations/{resource_path}` | conversations · pinned upstream forwarding |
| POST | `/v1/embeddings` | Text embeddings |
| DELETE | `/v1/files` | files · pinned upstream forwarding |
| GET | `/v1/files` | files · pinned upstream forwarding |
| PATCH | `/v1/files` | files · pinned upstream forwarding |
| POST | `/v1/files` | files · pinned upstream forwarding |
| DELETE | `/v1/files/{resource_path}` | files · pinned upstream forwarding |
| GET | `/v1/files/{resource_path}` | files · pinned upstream forwarding |
| PATCH | `/v1/files/{resource_path}` | files · pinned upstream forwarding |
| POST | `/v1/files/{resource_path}` | files · pinned upstream forwarding |
| DELETE | `/v1/fine_tuning` | fine_tuning · pinned upstream forwarding |
| GET | `/v1/fine_tuning` | fine_tuning · pinned upstream forwarding |
| PATCH | `/v1/fine_tuning` | fine_tuning · pinned upstream forwarding |
| POST | `/v1/fine_tuning` | fine_tuning · pinned upstream forwarding |
| DELETE | `/v1/fine_tuning/{resource_path}` | fine_tuning · pinned upstream forwarding |
| GET | `/v1/fine_tuning/{resource_path}` | fine_tuning · pinned upstream forwarding |
| PATCH | `/v1/fine_tuning/{resource_path}` | fine_tuning · pinned upstream forwarding |
| POST | `/v1/fine_tuning/{resource_path}` | fine_tuning · pinned upstream forwarding |
| DELETE | `/v1/images` | images · pinned upstream forwarding |
| GET | `/v1/images` | images · pinned upstream forwarding |
| PATCH | `/v1/images` | images · pinned upstream forwarding |
| POST | `/v1/images` | images · pinned upstream forwarding |
| POST | `/v1/images/edits` | Image editing |
| POST | `/v1/images/generations` | Image generation |
| GET | `/v1/images/jobs/{id}` | Read an Image Studio deployment job |
| GET | `/v1/images/jobs/{id}/{filename}` | Read an Image Studio deployment output |
| POST | `/v1/images/variations` | Image variations |
| DELETE | `/v1/images/{resource_path}` | images · pinned upstream forwarding |
| GET | `/v1/images/{resource_path}` | images · pinned upstream forwarding |
| PATCH | `/v1/images/{resource_path}` | images · pinned upstream forwarding |
| POST | `/v1/images/{resource_path}` | images · pinned upstream forwarding |
| DELETE | `/v1/messages` | messages · pinned upstream forwarding |
| GET | `/v1/messages` | messages · pinned upstream forwarding |
| PATCH | `/v1/messages` | messages · pinned upstream forwarding |
| POST | `/v1/messages` | Anthropic Messages |
| DELETE | `/v1/messages/{resource_path}` | messages · pinned upstream forwarding |
| GET | `/v1/messages/{resource_path}` | messages · pinned upstream forwarding |
| PATCH | `/v1/messages/{resource_path}` | messages · pinned upstream forwarding |
| POST | `/v1/messages/{resource_path}` | messages · pinned upstream forwarding |
| POST | `/v1/ocr` | Unified OCR for Immich, PaddleOCR Serving and OpenAI-compatible vision (V-Scheduler extension) |
| POST | `/v1/ml/predictions` | ML Server image inference extension |
| POST | `/v1/ml/video/structure` | ML Server video structure task |
| GET | `/v1/ml/video/structure/tasks/{task_id}` | Query an ML Server video structure task |
| DELETE | `/v1/models` | models · pinned upstream forwarding |
| GET | `/v1/models` | Model list |
| PATCH | `/v1/models` | models · pinned upstream forwarding |
| POST | `/v1/models` | models · pinned upstream forwarding |
| DELETE | `/v1/models/{resource_path}` | models · pinned upstream forwarding |
| GET | `/v1/models/{resource_path}` | models · pinned upstream forwarding |
| PATCH | `/v1/models/{resource_path}` | models · pinned upstream forwarding |
| POST | `/v1/models/{resource_path}` | models · pinned upstream forwarding |
| POST | `/v1/moderations` | Content moderation |
| DELETE | `/v1/realtime` | realtime · pinned upstream forwarding |
| GET | `/v1/realtime` | realtime · pinned upstream forwarding |
| PATCH | `/v1/realtime` | realtime · pinned upstream forwarding |
| POST | `/v1/realtime` | realtime · pinned upstream forwarding |
| DELETE | `/v1/realtime/{resource_path}` | realtime · pinned upstream forwarding |
| GET | `/v1/realtime/{resource_path}` | realtime · pinned upstream forwarding |
| PATCH | `/v1/realtime/{resource_path}` | realtime · pinned upstream forwarding |
| POST | `/v1/realtime/{resource_path}` | realtime · pinned upstream forwarding |
| POST | `/v1/rerank` | Reranking (compatible extension, not an OpenAI standard) |
| DELETE | `/v1/responses` | responses · pinned upstream forwarding |
| GET | `/v1/responses` | responses · pinned upstream forwarding |
| PATCH | `/v1/responses` | responses · pinned upstream forwarding |
| POST | `/v1/responses` | Responses multimodal output |
| POST | `/v1/responses/compact` | Responses context compaction |
| DELETE | `/v1/responses/{resource_path}` | responses · pinned upstream forwarding |
| GET | `/v1/responses/{resource_path}` | responses · pinned upstream forwarding |
| PATCH | `/v1/responses/{resource_path}` | responses · pinned upstream forwarding |
| POST | `/v1/responses/{resource_path}` | responses · pinned upstream forwarding |
| DELETE | `/v1/skills` | skills · pinned upstream forwarding |
| GET | `/v1/skills` | skills · pinned upstream forwarding |
| PATCH | `/v1/skills` | skills · pinned upstream forwarding |
| POST | `/v1/skills` | skills · pinned upstream forwarding |
| DELETE | `/v1/skills/{resource_path}` | skills · pinned upstream forwarding |
| GET | `/v1/skills/{resource_path}` | skills · pinned upstream forwarding |
| PATCH | `/v1/skills/{resource_path}` | skills · pinned upstream forwarding |
| POST | `/v1/skills/{resource_path}` | skills · pinned upstream forwarding |
| DELETE | `/v1/threads` | threads · pinned upstream forwarding |
| GET | `/v1/threads` | threads · pinned upstream forwarding |
| PATCH | `/v1/threads` | threads · pinned upstream forwarding |
| POST | `/v1/threads` | threads · pinned upstream forwarding |
| DELETE | `/v1/threads/{resource_path}` | threads · pinned upstream forwarding |
| GET | `/v1/threads/{resource_path}` | threads · pinned upstream forwarding |
| PATCH | `/v1/threads/{resource_path}` | threads · pinned upstream forwarding |
| POST | `/v1/threads/{resource_path}` | threads · pinned upstream forwarding |
| DELETE | `/v1/uploads` | uploads · pinned upstream forwarding |
| GET | `/v1/uploads` | uploads · pinned upstream forwarding |
| PATCH | `/v1/uploads` | uploads · pinned upstream forwarding |
| POST | `/v1/uploads` | uploads · pinned upstream forwarding |
| DELETE | `/v1/uploads/{resource_path}` | uploads · pinned upstream forwarding |
| GET | `/v1/uploads/{resource_path}` | uploads · pinned upstream forwarding |
| PATCH | `/v1/uploads/{resource_path}` | uploads · pinned upstream forwarding |
| POST | `/v1/uploads/{resource_path}` | uploads · pinned upstream forwarding |
| DELETE | `/v1/vector_stores` | vector_stores · pinned upstream forwarding |
| GET | `/v1/vector_stores` | vector_stores · pinned upstream forwarding |
| PATCH | `/v1/vector_stores` | vector_stores · pinned upstream forwarding |
| POST | `/v1/vector_stores` | vector_stores · pinned upstream forwarding |
| DELETE | `/v1/vector_stores/{resource_path}` | vector_stores · pinned upstream forwarding |
| GET | `/v1/vector_stores/{resource_path}` | vector_stores · pinned upstream forwarding |
| PATCH | `/v1/vector_stores/{resource_path}` | vector_stores · pinned upstream forwarding |
| POST | `/v1/vector_stores/{resource_path}` | vector_stores · pinned upstream forwarding |
| DELETE | `/v1/videos` | videos · pinned upstream forwarding |
| GET | `/v1/videos` | videos · pinned upstream forwarding |
| PATCH | `/v1/videos` | videos · pinned upstream forwarding |
| POST | `/v1/videos` | videos · pinned upstream forwarding |
| POST | `/v1/videos/generations` | Video generation |
| DELETE | `/v1/videos/{resource_path}` | videos · pinned upstream forwarding |
| GET | `/v1/videos/{resource_path}` | videos · pinned upstream forwarding |
| PATCH | `/v1/videos/{resource_path}` | videos · pinned upstream forwarding |
| POST | `/v1/videos/{resource_path}` | videos · pinned upstream forwarding |
| GET | `/readyz` | Model catalog readiness |
| GET | `/api/v1/inference-queue` | Inference waiting queue |
| DELETE | `/api/v1/inference-queue/{id}` | Cancel waiting inference |
| GET | `/api/v1/ollama-preload` | 读取内置 Ollama 预热设置 |
| PUT | `/api/v1/ollama-preload` | 更新指定 Ollama 实例的预热开关 |
| GET | `/api/v1/model-residency` | Model residency and unloading policy |
| PUT | `/api/v1/model-residency` | Set idle retention duration |
| GET | `/api/v1/model-lifecycle` | Weights, services, routes and scheduler linkage |
| POST | `/v1/decisions` | OpenAI Decisions |
| POST | `/v1/systemone` | Jev / System One typed decisions |
| GET | `/api/v1/auto-routing` | Auto configuration |
| PUT | `/api/v1/auto-routing` | Set Auto routing |
| POST | `/api/v1/auto-routing/test` | Test Auto routing |
| GET | `/api/v1/auto-routing/candidates` | Auto candidate catalog |
| GET | `/api/v1/provider-catalog` | Models.dev provider catalog |
| GET | `/api/v1/provider-catalog/{provider}` | Models.dev provider catalog |
| GET | `/api/v1/api-keys` | My API keys |
| POST | `/api/v1/api-keys` | Create a personal API key |
| DELETE | `/api/v1/api-keys/{id}` | Revoke an API key |
| GET | `/api/v1/models/access-key` | List keys for a model / 列出模型 Key |
| POST | `/api/v1/models/access-key` | Create a named key / 新增具名 Key |
| DELETE | `/api/v1/models/access-key` | Revoke one key / 撤销指定 Key |
| PUT | `/api/v1/models/access-key` | Rotate the legacy key / 轮换旧版 Key |
| PUT | `/api/v1/model-routing` | Set per-model direct admission |

调用内置 Image Studio 时，可在 JSON 或 multipart/form-data 中传入 `compute_deployment_id`，以 32 位小写十六进制 ID 选择已登记的远端部署。指定部署需要 VOS 用户 Bearer token。省略、空字符串或 JSON null 使用原有部署路径。请求返回 202 和原生任务 `image_studio_job`。到 Image Studio 查询任务，在 V-Scheduler 的调度任务中核对 `node_id`。模型尚未登记时返回 `409 COMPUTE_MODEL_NOT_REGISTERED`。

For the built-in Image Studio upstream, use `compute_deployment_id` in JSON or multipart/form-data to select a registered remote deployment. Provide its 32-character lowercase hexadecimal ID and a VOS user Bearer token. Omitting the field, sending an empty string, or using JSON null preserves the usual placement. The HTTP 202 response includes `image_studio_job`. Poll Image Studio for the job and check the Scheduler task’s `node_id` for its placement. An unregistered model returns `409 COMPUTE_MODEL_NOT_REGISTERED`.

「模型与上游」的模型行显示已就绪的远端执行节点，可在「测试」或「调用方式」选择节点。选择后请求仍使用上述协议。 In Models & Providers, use the node selector under Test or API usage for a model with a ready placement. The request uses the contract above.

<a id="controller"></a>
### 通过 Scheduler 选择 V-Voice 执行节点

同域网关基址 `/api/com.ictrek.v-scheduler`，容器网络基址 `http://v-scheduler:8080`。这两条接口均传当前用户的 `Authorization: Bearer <VOS token>`。

- `GET /api/v1/voice/compute/placements` 返回 `items[]`，每项有字符串 `deployment_id`、`model_id`、`executor_id`、`node_id`、`profile`、`task_type`。当前为 `sensevoice-int8` / `voice.transcribe`。列表为空时无可调用远端部署。
- `POST /api/v1/voice/compute/transcriptions` 用 multipart 提交所选条目的 `deployment_id`、`executor_id`、`file` 及可选 `language`。音频支持 WAV、FLAC、MP3、OGG、M4A，最多 20 MiB，另受节点实测时长和采样率约束。返回 `task_id`、实际 `node_id`、`executor_id`、`deployment_id` 和 `transcription`。断开请求或超时会请求取消；仅在核对执行器和实际节点后返回成功。
- 401 检查登录，403 检查身份类型，409 刷新部署选项，413 缩减音频，415 检查 multipart 内容类型，422 检查表单与格式，429 等待资源，502 检查执行回执，503/504 检查 V-Voice 和执行节点。


## Controller / 调度管理

Base: `http://v-scheduler:38120/api/v1`. [Complete OpenAPI](../api/openapi-v1.json)

| Method | Path | Purpose / 用途 |
| --- | --- | --- |
| GET | `/setup` | 读取数据库初始化状态 |
| POST | `/setup` | 初始化或继续配置数据库 |
| GET | `/discovery` | Discover capabilities |
| GET | `/openapi.json` | Read API specification |
| GET | `/executors` | Available executors |
| POST | `/tasks` | Submit a task |
| GET | `/tasks` | List tasks |
| GET | `/tasks/{id}` | Get task details |
| DELETE | `/tasks/{id}` | Delete task record |
| POST | `/tasks/{id}/cancel` | Cancel task |
| POST | `/tasks/{id}/retry` | Retry task manually |
| GET | `/tasks/{id}/attempts` | Attempt history |
| GET | `/events` | Incremental events |
| GET | `/nodes` | Nodes and placements |
| POST | `/nodes/{id}/drain` | Drain a node |
| GET | `/reservations` | Unreleased reservations |
| POST | `/permits` | Acquire online permit |
| GET | `/permits` | List scoped permit history |
| POST | `/permits/{id}/verify` | Claim or verify a bound backend execution permit |
| POST | `/permits/{id}/renew` | Renew online permit |
| POST | `/permits/{id}/release` | Release online permit |
| POST | `/permits/{id}/confirm-stopped` | Confirm stopped execution |
| GET | `/workers/{id}/resources` | Read one node's resource snapshot |
| POST | `/workers/{id}/heartbeat` | Worker heartbeat |
| POST | `/workers/{id}/commands/claim` | Claim execution commands. Optional `application_backends_only` defaults to false; optional `lanes` declares the parallel channels the worker supports and is capped by the node channel count. / 领取执行命令，可用 `application_backends_only` 仅领取应用后端任务，默认 false；可选 `lanes` 声明 worker 支持的并发通道数，实际并发受节点通道数限制。 |
| POST | `/attempts/{id}/renew` | Renew execution lease |
| POST | `/attempts/{id}/report` | Report execution status |
| POST | `/permits/{id}/delegate` | Transfer asynchronous ownership |
| POST | `/delegations/verify` | Acquire linked permit |
| GET | `/statistics` | Operational statistics |
| GET | `/tasks/{id}/events` | Task status timeline |
| POST | `/tasks/status` | Report the latest task status / 上报任务最新状态 |
| GET | `/tasks/status` | List the latest status per business task / 按业务任务列出最新状态 |
| GET | `/tasks/status/{id}` | Read one task status, health and scheduler lifecycle / 查询单个任务的状态、健康与调度生命周期 |
| GET | `/management` | Read node management |
| GET | `/model-budgets` | List built-in model budgets |
| POST | `/model-budgets/calibrate` | Calibrate or directly pass a built-in model budget |
| POST | `/model-budgets/restore` | Restore the automatic built-in model budget |

已校准的 Ollama 对话模型可以用 max_completion_tokens 或 max_tokens 指定输出上限。两者共用同一预算，同时设置或超出预算时返回 HTTP 422。
### 传统 CV 任务状态接入 / Traditional CV task status

应用按 `app_id + algorithm_id + app_task_id` 关联任务，控制器返回全局唯一的调度任务 ID。协议字段与[《任务状态感知系统详细设计》](https://twp99wyutbs.feishu.cn/docx/U2fQdLAhyomUt9xpBxxczQNTnZe)一致：

```json
{
  "version": "1.0",
  "event_type": "task.status.update",
  "event_id": "fa2b6988-2807-4543-bb13-07ad658fb549",
  "algorithm_id": "algo_stream_video_analyze",
  "task_id": "camera-003-analysis",
  "state": "RUNNING",
  "progress": 37.5,
  "stage": "detect_and_track",
  "message": "正在处理视频",
  "timestamp": 1736659820123,
  "extensions": {
    "camera_id": "camera-003",
    "processed_frames": 183420,
    "last_input_frame_ts_ms": 1736659820001,
    "last_inference_ts_ms": 1736659820003,
    "queue_depth": 2,
    "sequence": 128
  }
}
```

- `event_id` 是去重键，参考协议中的 `seq` 与之等价；同时出现且不一致时拒绝写入。重复上报返回既有版本号，不重复计数。
- `extensions.sequence` 用于同一次执行内排序；迟到或重复序号的事件照常入库，但不回写当前快照，终态不被迟到的 `RUNNING` 覆盖。
- 进度按 0–100 上报，控制器内部存 0–1；查询时对外仍返回 0–100。
- 对外状态只有 `PENDING/RUNNING/SUCCESS/FAILED`。取消、失联与等待停止确认不伪装成算法失败，它们在 `scheduler` 字段中单独呈现。
- 状态事件是事实记录：它不改变执行权、不释放预约，也不触发取消与重试。
- `GET /tasks/status/{id}` 的 `id` 可传调度任务 ID、任务组 ID 或业务任务 ID；任务组返回分片明细与聚合进度。
- `health` 取值为 `HEALTHY`、`DEGRADED`、`STALLED`、`INPUT_LOST`、`WORKER_LOST`、`NODE_LOST`、`UNKNOWN` 或 `PAUSED`。判据只用处理完成帧数：没有检测目标不等于推理停止。

| POST | `/enrollments` | Create enrollment invitation |
| POST | `/enrollments/{id}/revoke` | Revoke enrollment invitation |
| POST | `/workers/register` | Register external worker |
| POST | `/nodes/{id}/approve` | Approve node and budget |
| POST | `/nodes/{id}` | Update node budget |
| POST | `/nodes/{id}/revoke` | Revoke external node |
| POST | `/workers/{id}/executors` | Propose executors |
| POST | `/executors/{id}` | Approve or disable executor |
| POST | `/service-identities` | Create scoped service identity |
| POST | `/service-identities/{id}/revoke` | Revoke scoped service identity |
| POST | `/node-sources/modelinfer/{id}` | Save VOS App node budget plan |
| POST | `/node-sources/modelinfer/{id}/control` | Reserved VOS App remote control contract |
| GET | `/managed-nodes` | List SSH compute nodes with optional compatibility filtering / 查看和筛选 SSH 算力节点 |
| POST | `/managed-nodes` | Verify and save a node connection / 验证并保存节点连接 |
| PUT | `/managed-nodes/{id}` | Update a saved node / 更新节点 |
| DELETE | `/managed-nodes/{id}` | Remove a saved node connection / 移除节点连接 |
| POST | `/managed-nodes/model-hub-check` | Check the target Model Hub for a new node draft / 检查新增节点草稿的目标 Model Hub |
| POST | `/managed-nodes/{id}/model-hub-check` | Check the target Model Hub for an edited node draft / 检查编辑节点草稿的目标 Model Hub |
| POST | `/managed-nodes/{id}/rescan` | Rescan a saved node / 重新扫描节点 |
| POST | `/managed-nodes/{id}/runtime` | Verify image pull and container start / 验证镜像拉取和容器启动 |
| GET | `/backend-deployment-access` | List application grants / 列出应用授权 |
| GET | `/backend-deployment-access/{app_id}` | Read application backend access / 读取应用后端部署授权 |
| PUT | `/backend-deployment-access/{app_id}` | Grant application backend access / 设置应用后端部署授权 |
| GET | `/deployment-policies` | List approved executor policies / 查看已批准执行器的部署策略 |
| PUT | `/deployment-policies` | Update one binding for future assignments / 更新单个绑定，对后续分配生效 |
| GET | `/deployment-policies/{id}/history` | Last 30 successful attempts, newest first, excluding queue time / 最近 30 次成功执行，倒序，不计排队 |
| GET | `/backend-deployments` | List application backend deployments / 列出应用后端部署 |
| POST | `/backend-deployments` | Deploy an application backend / 创建应用后端部署 |
| GET | `/backend-deployments/{id}` | Read a backend deployment / 读取一个应用后端部署 |
| DELETE | `/backend-deployments/{id}` | Remove an application backend / 删除应用后端部署 |
| POST | `/backend-deployments/{id}/start` | Start a stopped or failed backend / 启动已停止或失败的后端 |
| POST | `/backend-deployments/{id}/stop` | Stop an application backend / 停止应用后端 |
| GET | `/compute-profiles` | List built-in and custom compute Profiles / 读取内置及自定义 Profile |
| POST | `/compute-profiles` | Register a custom compute Profile / 登记自定义 Profile |
| GET | `/inference/images/catalog` | Read the latest tags from Feishu, independently by column / 按列实时读取飞书最新镜像 |
| POST | `/inference/images/nodes/{id}` | Check, pull, repair, or remove an image on a managed node / 查询、拉取、修复或删除节点镜像 |
| GET | `/inference/images` | Read the legacy registered image list / 读取旧版登记的镜像 |
| POST | `/inference/images` | Register an image reference and supported Profiles / 登记推理镜像和适用 Profile |
| GET | `/inference/migration/preview` | Inspect the legacy ModelInfer database before migration / 预检旧 ModelInfer 数据库 |
| POST | `/inference/migration/import` | Import the verified ModelInfer snapshot / 导入已校验的 ModelInfer 快照 |
| GET | `/inference/runtime/service-health` | Read inference settings health / 读取推理设置详细健康状态 |
| GET | `/inference/runtime/health` | Inspect the embedded inference runtime / 查看内置推理运行时 |
| GET | `/inference/runtime/{*path}` | Forward authenticated ModelInfer requests / 转发已认证的 ModelInfer 请求 |
| POST | `/inference/runtime/{*path}` | Forward authenticated ModelInfer requests / 转发已认证的 ModelInfer 请求 |
| PUT | `/inference/runtime/{*path}` | Forward authenticated ModelInfer requests / 转发已认证的 ModelInfer 请求 |
| DELETE | `/inference/runtime/{*path}` | Forward authenticated ModelInfer requests / 转发已认证的 ModelInfer 请求 |
| GET | `/cluster/runtime/{*path}` | Forward administrator Cluster Manager requests / 转发管理员集群管理请求 |
| POST | `/cluster/runtime/{*path}` | Forward administrator Cluster Manager requests / 转发管理员集群管理请求 |
| PUT | `/cluster/runtime/{*path}` | Forward administrator Cluster Manager requests / 转发管理员集群管理请求 |
| DELETE | `/cluster/runtime/{*path}` | Forward administrator Cluster Manager requests / 转发管理员集群管理请求 |
| GET | `/backend-deployments/{id}/model-hub` | Check access to the read-only Model Hub share / 检查只读 Model Hub 共享 |
| GET | `/backend-deployments/{id}/model-hub/models` | List ready local weights / 列出目标 Model Hub 已就绪权重 |
| GET | `/backend-deployments/{id}/model-hub/downloads` | Poll target downloads / 查询目标节点下载 |
| POST | `/backend-deployments/{id}/model-hub/downloads` | Download on the selected node / 在所选节点下载 |
| GET | `/backend-deployments/{id}/model-hub/models/{model_id}/manifest` | Read a supported model’s verified source layout and digest for local reuse / 读取目标节点模型的本地共享清单 |
| POST | `/backend-deployments/{id}/transfers` | Prepare shared weights or create/resume a weight transfer / 准备共享权重或创建、续传权重 |
| GET | `/backend-deployments/{id}/transfers/{transfer_id}` | Read received offsets / 查询已接收偏移 |
| PUT | `/backend-deployments/{id}/transfers/{transfer_id}/files/{file_id}` | Write one chunk at a byte offset / 按字节偏移上传分块 |
| POST | `/backend-deployments/{id}/transfers/{transfer_id}/complete` | Verify file sizes and SHA-256 / 验证文件尺寸和 SHA-256 |
| GET | `/backend-deployments/{id}/models` | List currently selectable execution placements |
| POST | `/backend-deployments/{id}/models` | Bind a verified model to the calibrated target executor / 将已校验的模型登记到目标节点的校准执行器 |
| DELETE | `/backend-deployments/{id}/models/{model_id}` | 删除远端模型副本和调度登记 / Delete the remote model copy and scheduling registration |
| POST | `/backend-deployments/{id}/executions/{attempt_id}/{action}` | Start, inspect or cancel a fenced attempt / 启动、查询或取消指定代次的执行 |
| PUT | `/backend-deployments/{id}/executions/{attempt_id}/inputs/reference` | Upload a reference image chunk / 上传参考图分块 |
| GET | `/backend-deployments/{id}/executions/{attempt_id}/outputs/{file_id}` | Download a result chunk / 下载产物分块 |
| POST | `/workers/{id}/application-executions/{attempt_id}/{action}` | Dispatch an assigned attempt for the active worker session / 为当前节点会话分派执行 |

Check `model-hub` first. When `state` is `ready`, send `source: "shared"` and each file's `shared_path` relative to the Model Hub root. Run `complete` to verify the files. If the probe returns `unavailable` or preparation returns `409 BACKEND_SHARED_MODEL_HUB_UNAVAILABLE`, omit `source` and `shared_path` and upload the files in chunks. Each request still requires the deployment's current grants.

See the [cross-node model weight transfer specification](model-weight-transfer.md) for requests, receipts, resume behavior and worker storage. 完整请求、回执、续传和目标目录参见[跨节点权重传输规范](model-weight-transfer.md)。

先查询 `model-hub`。若 `state` 为 `ready`，创建清单时传 `source: "shared"` 和每个文件相对 Model Hub 根目录的 `shared_path`，再调用 `complete` 校验文件。若探测返回 `unavailable` 或准备时返回 `409 BACKEND_SHARED_MODEL_HUB_UNAVAILABLE`，省略 `source` 和 `shared_path`，按分块上传文件。每个请求仍需要部署的当前授权。

After a transfer reports `verified: true`, post its `model_id` and `transfer_id` to `/backend-deployments/{id}/models`. The response gives `executor_id`, `node_id`, the runtime `profile`, and the calibrated `model_limits` and `model_parameters`. Scheduler requires a matching node report and a measured calibration. Deployment owners need current grants for the target and image repository. Stop or removal returns `409 BACKEND_TASKS_ACTIVE` while the deployment has queued or active work.

传输返回 `verified: true` 后，将 `model_id` 和 `transfer_id` 提交到 `/backend-deployments/{id}/models`。响应提供 `executor_id`、`node_id`、运行 `profile` 及实测校准的 `model_limits` 和 `model_parameters`。Scheduler 检查实际节点报告与实测校准是否匹配，部署所有方使用已登记节点及其应用发布镜像清单。有排队或执行中的任务时，停止或移除返回 `409 BACKEND_TASKS_ACTIVE`。

The execution actions are `start`, `inspect`, and `cancel`. The app sends `task_id` and `fence`, and provides a job description when starting. Worker dispatch uses `session_id` and `fence`. File requests use the `X-Scheduler-Fence` header and the byte `offset` query field. Upload at most 1 MiB per request and 20 MiB per reference image. Download receipts contain `file_id`, `offset`, `size_bytes`, `sha256`, and `data_b64`. Check the total size and SHA-256 before storing the output.

执行动作包括 `start`、`inspect` 和 `cancel`。应用提交 `task_id` 和 `fence`，启动时同时提交任务描述。节点分派使用 `session_id` 和 `fence`。文件请求使用 `X-Scheduler-Fence` 请求头和字节偏移查询参数 `offset`。每次最多上传 1 MiB，单份参考图最多 20 MiB。下载回执包含 `file_id`、`offset`、`size_bytes`、`sha256` 和 `data_b64`。保存产物前检查完整文件的长度和 SHA-256。
| GET | `/image-hub/runtime/{*path}` | Stream administrator Image Hub requests / 流式转发管理员镜像仓库请求 |
| POST | `/image-hub/runtime/{*path}` | Stream administrator Image Hub requests / 流式转发管理员镜像仓库请求 |
| PUT | `/image-hub/runtime/{*path}` | Stream administrator Image Hub requests / 流式转发管理员镜像仓库请求 |
| DELETE | `/image-hub/runtime/{*path}` | Stream administrator Image Hub requests / 流式转发管理员镜像仓库请求 |
| POST | `/inference-waiters` | Internal bounded admission priority hints |
| POST | `/permits/{id}/reuse-resident` | Rotate a reserved built-in resident execution proof |
| POST | `/permits/inspect` | Inspect current binding and execution-node eligibility without reserving resources |
| GET | `/integrations` | Application integration status |
| POST | `/integrations` | Register application lifecycle |
| DELETE | `/integrations` | Unregister idle application lifecycle |
| POST | `/integrations/heartbeat` | Application heartbeat and stop commands |
| POST | `/permits/{id}/stop` | Request model execution stop |
| POST | `/permits/{id}/stopped` | Confirm native exit and unloading |
| POST | `/permits/{id}/park-resident` | Park an owned Ollama model after native compute is confirmed idle |
| POST | `/permits/wait` | Wait for native inference admission without starting inference |
| POST | `/integrations/executions` | 启动已注册应用计算 |

The administrator `GET /nodes` response exposes SSH host utilization in `modelinfer_source.node.host_resources` when sampling succeeds. Check source freshness and the sample timestamp before use. `capacities` holds scheduling budgets.

管理员调用 `GET /nodes` 可从 `modelinfer_source.node.host_resources` 读取 SSH 采集的实际资源。请检查数据源和采样时间是否仍有效。`capacities` 保存调度预算。

<a id="weights"></a>
## Weights / 权重管理

Base: `http://v-scheduler:6005`. [Complete OpenAPI](../api/model-management.openapi.json)

| Method | Path | Purpose / 用途 |
| --- | --- | --- |
| GET | `/api/v1/models` | List local models; status=ready/all/pulling/failed/deleting |
| DELETE | `/api/v1/models` | Safely delete an unreferenced model; model_id query |
| POST | `/api/v1/models/pull` | Download full model, exact selected files or append files |
| POST | `/api/v1/models/update` | Update installed model; preserve old snapshot on failure |
| POST | `/api/v1/models/check-update` | Check one model version |
| POST | `/api/v1/models/check-updates` | Check all installed model versions |
| POST | `/api/v1/models/sync` | Scan storage and refresh active HF/MS sizes. Counters include only new registrations. If the directory is missing or empty, or current is invalid, scanning keeps the HF/MS record as failed with size 0. GET /api/v1/models?status=all includes it, while the default ready list excludes it. Restore the original path and files and scan again to recover automatically. Older snapshots are not substituted. / 扫描并刷新当前版本大小，计数仅含新增模型。目录缺失、为空或 current 链接失效时，同步会保留 HF/MS 记录并标为 failed，大小归零。用 GET /api/v1/models?status=all 可查看，默认就绪列表不再返回该模型。恢复原路径和有效文件后再次同步会自动恢复就绪，不会自动改用旧快照。 |
| POST | `/api/v1/models/cleanup` | Clean inactive download staging |
| GET | `/api/v1/models/repository-files` | List remote HF/MS repository files without downloading weights |
| GET | `/api/v1/models/files` | List actual files in the current local snapshot |
| POST | `/api/v1/models/import-archive` | Import zip/tar archive with multipart form |
| GET | `/api/v1/tasks` | Latest download task per model |
| GET | `/api/v1/tasks/detail/{id}` | Download task progress, speed, ETA and failure |
| DELETE | `/api/v1/tasks/{id}` | Delete task record without deleting model |
| POST | `/api/v1/tasks/{id}/cancel` | Cancel owned download and restore old model |
| POST | `/api/v1/tasks/{id}/retry` | Retry failed download with original file selection |
| GET | `/api/v1/aliases` | List model aliases |
| POST | `/api/v1/aliases` | Create model alias |
| DELETE | `/api/v1/aliases/{id}` | Delete model alias |
| GET | `/api/v1/containers` | List model container references |
| POST | `/api/v1/containers/bind` | Declare container model reference |
| DELETE | `/api/v1/containers/unbind` | Remove container reference |
| GET | `/api/v1/inference-services` | List external inference services; include_builtin optional |
| POST | `/api/v1/inference-services/register` | Register Ollama/OpenAI/custom management contract |
| GET | `/api/v1/inference-services/{id}` | Inspect service health, models, live metrics and slots |
| DELETE | `/api/v1/inference-services/{id}` | Delete service registration |
| POST | `/api/v1/inference-services/{id}/models/start` | Start model and confirm running state |
| POST | `/api/v1/inference-services/{id}/models/stop` | Stop model and confirm stopped state |
| GET | `/api/v1/ollama/runtime` | Inspect three builtin Ollama instances |
| POST | `/api/v1/ollama/runtime/start` | Load model in qa/embedding/rerank instance |
| POST | `/api/v1/ollama/runtime/stop` | Unload model |
| GET | `/api/v1/integration` | Configured internal endpoints and host port mappings |
| GET | `/api/v1/version` | Installed VOS app version, profile and every service image/tag |

<a id="errors"></a>
## Errors / 错误与恢复

| Status/code | Action / 处理 |
| --- | --- |
| 401 / 403 | Check VOS identity, owner/admin role and key scope / 检查身份、所有者、管理员与 Key 范围 |
| 409 | Refresh state/revision or confirm stop before retry / 刷新配置版本或等待确认停止 |
| 429 | Honor Retry-After; request a bounded queue wait / 按提示重试或使用有界队列等待 |
| SCHEDULER_BINDING_MISSING | Approve/bind node, executor and model resources / 完成节点、执行器和模型预算绑定 |
| SCHEDULER_BINDING_INVALID | Inspect integration status and rebind / 检查接入状态并重建有效绑定 |
| MODEL_RESOURCE_POLICY_NOT_APPROVED | Approve this model's budget and refresh binding / 批准该模型预算并刷新绑定 |
| SCHEDULER_ADMISSION_TIMEOUT | Inspect controller/database health; no upstream computation started / 检查控制器和数据库状态，请求尚未送上游 |
| Upstream 400 context length | Reduce input/output or adjust upstream context; direct admission cannot increase it / 缩短上下文或修改上游限制，直接放行不会扩大上下文 |

All business codes and envelopes: [error contract](../api/error-contract.json). Preserve `request_id` when collecting diagnostics; do not log tokens or secrets. Network restrictions on some mainland-China test hosts may prevent access to overseas providers; verify connectivity from the host running V-Scheduler, not only from your browser.

全部业务码及错误包结构见错误契约。排查保留 request_id，不记录 token/Key。部分中国大陆测试机可能因网络限制无法连接境外 API，应从实际运行 V-Scheduler 的主机检查连通性。

## Model key response behavior / 模型 Key 返回值

在模型设置中打开「模型访问 Key」，生成或设置后，从「局域网客户端配置」复制 OpenAI 兼容客户端需要的 Base URL、API Key 和完整模型 ID。远程访问 VOS 时，将 Base URL 的主机改为该客户端可达的 VOS 局域网地址。个人 Key 从顶栏「API Key」进入。

Open **Model access key** in the model settings. After generating or setting the key, copy the Base URL, API key, and qualified model ID from **LAN client setup** into an OpenAI-compatible client. If you opened VOS remotely, use a VOS LAN address reachable from the client. Manage personal keys from **API Key** in the header.

access_key=true 自动生成时，仅本次响应的 model_access_keys[].api_key 返回完整 Key；请立即保存。字符串表示设置调用方已有的自定义 Key，成功响应只返回模型与 Key 元数据，不回显 api_key。null 表示撤销，返回 key:null。省略 access_key 的注册请求保留已有 Key，不返回原 Key。

Only access_key=true returns the generated secret in model_access_keys[].api_key, once in that response; save it immediately. A string sets a caller-supplied key and returns model/key metadata without an api_key echo. null revokes and returns key:null. Registration with access_key omitted preserves the existing key and never returns its secret.

GET /api/v1/api-keys 只能查看本人 Key 的 id、name、prefix、models、active 和时间等元数据，不返回明文或 hash。遗失自动生成的 Key 后无法找回，请重新生成或设置替换；该模型旧 Key 随即失效，不影响其他模型及个人 Key。操作需要所有者或管理员的 VOS token，不能使用推理 Key。响应 model 使用内部 upstream_id/native_model_id，与请求可使用的公开完整模型 id 含义不同。

GET /api/v1/api-keys lists only the current owner’s metadata such as id, name, prefix, models, active and timestamps, never secrets or hashes. A lost generated key cannot be recovered: generate or set a replacement. The old key stops authorizing this model; other models and personal keys are unaffected. Use the owner/admin VOS token, not an inference key. Response model is internal upstream_id/native_model_id; the request may use the public qualified model id.

```text
# PUT /api/v1/models/access-key
# Authorization: Bearer $VOS_TOKEN (owner or administrator)
# Generate a new model access key:
{
  "upstream_id": "deepseek",
  "model": "api.deepseek.com/deepseek-flash",
  "access_key": true
}
# HTTP 200 — example placeholders, not usable secrets:
{
  "model_access_keys": [
    {
      "model": "deepseek/deepseek-flash",
      "key": {
        "id": "<key-id>",
        "name": "Model: deepseek/deepseek-flash",
        "prefix": "vs-key-<prefix>",
        "models": [
          "deepseek/deepseek-flash"
        ],
        "created_at": "<UTC timestamp>",
        "expires_at": null,
        "revoked_at": null,
        "active": true
      },
      "api_key": "vs-key-<complete-generated-key-returned-once>"
    }
  ]
}
# Set your own key (16..512 printable non-space ASCII characters):
{
  "upstream_id": "deepseek",
  "model": "api.deepseek.com/deepseek-flash",
  "access_key": "<your-own-strong-model-key>"
}
# HTTP 200 — metadata only; no api_key field:
{
  "model_access_keys": [
    {
      "model": "deepseek/deepseek-flash",
      "key": {
        "id": "<key-id>",
        "name": "Model: deepseek/deepseek-flash",
        "prefix": "custom-<hash-prefix>",
        "models": [
          "deepseek/deepseek-flash"
        ],
        "created_at": "<UTC timestamp>",
        "expires_at": null,
        "revoked_at": null,
        "active": true
      }
    }
  ]
}
# Revoke:
{
  "upstream_id": "deepseek",
  "model": "api.deepseek.com/deepseek-flash",
  "access_key": null
}
# HTTP 200:
{
  "model_access_keys": [
    {
      "model": "deepseek/deepseek-flash",
      "key": null
    }
  ]
}
# Query owner metadata (never retrieves complete keys):
curl -fsS "$GATEWAY/api/v1/api-keys" -H "Authorization: Bearer $VOS_TOKEN"
# Model registration uses the same response entries for access_key/model_access_keys.
```

普通心跳和重启后的完整快照恢复不会覆盖已保存的放行设置，也不会重新生成或撤销模型 Key。需要修改设置或轮换 Key 时，明确调用配置 API；恢复响应不返回原 Key。

Ordinary heartbeats and full-snapshot recovery after restart preserve saved direct settings and model keys; they do not regenerate or revoke keys. Use an explicit configuration/key API to change settings or rotate keys. Recovery never returns the existing secret.

## Response contracts / 响应字段与状态

Gateway-owned management operations use named response schemas in [English OpenAPI](../api/router-openapi-en.json) and [中文 OpenAPI](../api/router-openapi-zh-CN.json). The in-app **Model & gateway API** operations expand request parameters, nested fields, array items, nullable/alternative branches and every response status. **Scheduler API** also renders its operation contracts. API fields remain their original JSON spelling in both languages.

网关管理接口不是统一透传正文：`GET /api/v1/models` 返回 `{models:[...]}`，上游列表返回 `{upstreams:[...]}`，修改模型元数据返回 `{model:{...}}`，上游新增成功返回 **201 + 上游对象**；删除上游/注册返回 **204，无正文**。刷新或修改上游返回上游对象，不额外套 `data`。创建个人 Key 返回 `{api_key,key}`，查询与撤销只返回元数据；模型 Key 的一次性返回见前节。注册心跳既可能返回 online、removed，也可能在恢复时返回完整注册结果；客户端应按 `status` 和 `registration_required` 分支处理。

These schemas describe successful gateway-generated JSON, not a new envelope around inference or upstream resources. OpenAI/Anthropic streaming, audio/files, asynchronous native resources and errors keep their documented protocols. Inspect HTTP status and Content-Type before choosing JSON, SSE or binary handling. A 200 response to a dry-run Auto test can have an empty `resolved_model` and `reason=no_eligible_candidate`; inspect the decision rather than treating transport success as an executable selection.

以上 Schema 是网关自己的成功 JSON 契约，不会改变推理协议、原生资源接口或错误信封。Auto 测试成功返回 HTTP 200 时，仍可能 `resolved_model` 为空且 `reason=no_eligible_candidate`，需要读取分类和候选诊断，不能据 HTTP 成功推断已可执行。队列取消的 `execution_started` 可能为 null，表示取消先于请求入队被记录，不代表已收到原生停止证明。

`cargo run --locked --manifest-path ictrek.app/tools/package-tools/Cargo.toml -- verify-api-documentation .` checks route coverage, bilingual request/response/component parity, and success schemas for every management operation, including the distinct 201/204 cases. Runtime acceptance must additionally validate actual payloads against the schemas; route counts alone do not establish contract correctness.

## Protocol payloads and native resources / 推理协议与原生资源

The in-app operation details now include path/query/header parameters, required flags, nested request fields, every declared response status/media type and shared schemas. OpenAI Chat Completions/Completions/Responses, Anthropic Messages, embeddings, reranking, Decisions/System One, images and audio document their common request/response fields. Expand SSE responses for framing and terminal events; an HTTP 200 stream can still fail, and usage-only chunks can have no text. Tool deltas, reasoning deltas and ordinary text are distinct. Context size, supported tools/media, output format and usage details remain constrained by the actual model/upstream; bypassing admission does not change these limits.

应用内展开接口可查看路径/查询/Header、必填标记、嵌套请求、各状态和媒体类型及共享结构。OpenAI、Anthropic、向量、重排、Decisions/System One、图像与音频均说明公共请求/返回字段。SSE 需检查终态，HTTP200后仍可报错；纯 usage 片段可能没有正文，工具参数增量、思考增量、普通文字应分别处理。直接放行不改变模型上下文、工具解析或媒体支持。

Additional `/v1/*` resource routes are transparent native forwarding. Their availability, methods, request/response fields and success codes are owned by the selected upstream/version; a routed path does not promise that upstream supports all methods. Their contract uses `default` responses to preserve native JSON, files and SSE instead of falsely promising HTTP200 or a Scheduler wrapper. Read the native provider/resource OpenAPI for those extensions. For managed API operations the response data is described specifically; a reserved node-control operation returns 501 and is not documented as successful execution.

额外 `/v1/*` 资源是透明原生转发，是否可用、方法、字段和成功码由所选上游及版本决定，不因网关有路由就保证全部方法可用。此类契约使用 default 保留原生JSON/文件/SSE，不虚构HTTP200或统一调度包络，扩展字段应查所属协议。自有管理接口则提供具体数据结构；预留节点控制返回501，不能当作已执行。

## 模型适用领域与 Auto 每步选型

模型注册、编辑和批量设置领域的完整字段、权限、返回值和错误处理，见[模型适用领域](model-domains.md)。界面和 API 使用同一个共享分类目录，Auto 配置中的 domains 允许限定专业池及通用回退；每次新步骤按领域、复杂度及现有能力/资源条件重新选型，未完成工具续轮保留模型并要求同一会话 ID。

| 方法 | 路径 | 功能 |
| --- | --- | --- |
| GET | `/api/v1/model-domains` | 读取内置/自定义共享分类；返回 domains 数组 |
| POST | `/api/v1/model-domains` | VOS 用户新增共享分类；同名返回已有 ID |
| PATCH | `/api/v1/models/domains` | 原子替换 1–200 个模型的领域；支持管理员设置 auto/auto |

单个设置沿用 PATCH `/api/v1/models` 的 domains 字段；注册使用顶层 domains 默认值和 models[].domains 覆盖。Auto 也可通过 GET/PUT `/api/v1/auto-routing` 设置 domains（先读取最新 revision），POST `/api/v1/auto-routing/test` 查看本步骤分类及选择原因。省略 domains 保留已有值，[] 重置通用，未知 ID/null 拒绝。详见链接中的中英文示例及限制。

| 方法 | 路径 | 功能 |
| --- | --- | --- |
| GET | `/api/v1/model-speed` | [模型速度趋势：生成速度、首 Token 等待及逐次调用数据](model-speed.md) |

[应用后端部署与授权示例 / Application backend placement and access examples](application-backend-deployment.md)

### POST /v1/responses

Chat 转换接受省略 include、null、空数组或只含 reasoning.encrypted_content 的字符串数组。转换响应无加密推理项，其他选择项或格式无效时返回 400 INVALID_REQUEST。需要加密推理上下文时使用原生 Responses 上游。

### POST /v1/chat/completions and POST /v1/messages

V-Scheduler 兼容扩展 include 可省略，也可填 null、空数组或只包含 reasoning.encrypted_content 的字符串数组。网关在转发前移除此字段，响应不包含 Responses 推理项。其他选择项或格式无效时返回 400 INVALID_REQUEST。

### 模型能力和放行设置

在「模型与上游 → 添加单个模型」填写模型 ID，可直接设置模型类型、模型能力和支持接口。添加上游后可在探测列表逐个设置。API 使用 POST /api/v1/upstreams 的 models 数组，每项填写 id，可选 kind、capabilities、endpoints 和 metadata_override。手动添加或已注册的模型在「模型设置 → 编辑元数据」修改，API 使用 PATCH /api/v1/models，填写模型目录中的 model 和 upstream_id。只有上游所有者或管理员可以改。kind 为 chat、embedding 或 unknown，capabilities 和 endpoints 是字符串数组，未声明时沿用探测或按协议推断。注册模型的能力覆盖在重新注册后保留，metadata_override=false 立即恢复最近注册声明。注册模型的可见范围随上游。管理员可从上游已放行的模型行进入「放行与路由」，取消勾选并保存。API 使用 PUT /api/v1/upstreams/{id}/routing 的 direct=false，影响该上游下所有模型，单模型放行使用 PUT /api/v1/model-routing。

## 分节点 Ollama / Remote Ollama

| Method | Path | Operation |
| --- | --- | --- |
| GET | `/ollama-nodes` | List remote Ollama nodes |
| GET | `/ollama-nodes/{id}` | Read a remote Ollama deployment |
| PUT | `/ollama-nodes/{id}` | Deploy the node backend and Ollama containers or attach matching existing services |
| DELETE | `/ollama-nodes/{id}` | Remove remote Ollama management |
| GET | `/ollama-nodes/{id}/transfers` | List cross-node weight preparations |
| POST | `/ollama-nodes/{id}/transfers` | Prepare weights by target download, NFS or SSH / 统一准备目标权重 |
| POST | `/ollama-nodes/{id}/transfers/{job_id}/retry` | Resume a failed preparation / 续传失败的权重任务 |
| GET | `/ollama-nodes/{id}/models` | List node weights |
| DELETE | `/ollama-nodes/{id}/models` | Delete a model from the node |
| GET | `/ollama-nodes/{id}/models/files` | List HF or MS files on the node |
| POST | `/ollama-nodes/{id}/models/update` | Update a model on the node |
| POST | `/ollama-nodes/{id}/models/check-update` | Check a node model for updates |
| GET | `/ollama-nodes/{id}/downloads` | List model downloads on the target |
| POST | `/ollama-nodes/{id}/downloads` | Download directly on the target |
| GET | `/ollama-nodes/{id}/downloads/{task_id}` | Read a target-node download |
| POST | `/ollama-nodes/{id}/ocr` | Recognize an image using the managed node’s Ollama QA runtime |
| GET | `/ollama-nodes/{id}/runtime` | Inspect all three Ollama runtimes |
| POST | `/ollama-nodes/{id}/runtime/{role}/{action}` | Start or stop a model on a node |

[开发与调用 / Development and invocation](remote-ollama.md)

### VOS 远程浏览器会话

应用通过同源 HTTPS POST `/api/com.ictrek.v-scheduler/api/v1/browser-session` 与 VOS 建立或恢复应用会话。请求保留 VOS 设备路径。JSON 包含设备路径 `prefix` 和当前 VOS 用户标识 `subject`。初次授权提交 VOS 回调的 `code` 与 PKCE `code_verifier`，恢复会话使用应用的 HttpOnly Cookie。服务端只向浏览器返回短期 `access_token` 和剩余秒数 `expires_in`，并在同一浏览器标签间复用授权。无有效授权返回 401，跨站或非 HTTPS 请求返回 403，VOS 授权服务暂不可用返回 503。普通 API 调用仍使用 Bearer Token。


## 参考图许可自动绑定

参考图许可由 Scheduler 自动绑定下发：匹配标定中 reference_allowed=true 的模型进入排序后的 reference_models；省略或 false 默认不授权，非布尔值产生 invalid reference approval。异步绑定始终携带该数组，同步绑定不携带。该服务间字段不改变任务、许可或远端登记 API，接收应用须支持它才可使用参考图。可在「节点管理 → 应用统一接入」检查接入与预算，并在「API 文档 → 应用接入」查看契约。

服务间交接详见 [自动绑定](application-auto-binding.md)。

### CV scheduling and monitoring / 视觉调度与监控

Open Resources & Tasks → Status & statistics → Application task reports. Search by app, algorithm, camera, node, task or health. Refreshing from cursor zero also detects silent workers. 在资源与任务 → 状态与统计 → 应用任务上报中搜索应用、算法、相机、节点、任务或健康状态。页面定期重新获取当前快照，避免漏掉无新事件的失联任务。

Use the existing authenticated scheduler API base and scoped bearer credentials. Follow the OpenAPI schema for JSON field types. 使用调度服务原有地址和应用身份，字段类型见 OpenAPI。

| Operation / 操作 | Contract / 约定 |
|---|---|
| POST /tasks | Optional input_nodes restricts execution to listed approved nodes. An empty list allows all approved candidates. continuous defaults to false. Streams need an idempotent executor, max_attempts ≥ 2 and a heartbeat interval. 仅允许在输入可达节点执行，默认不限制。常驻流要求幂等重试和心跳，不能与分片组合。 |
| POST /tasks with shards | 1–64 unique business_task_id values with object parameters. depends_on references earlier IDs only. Send Idempotency-Key. A replay returns the group, a changed request with the same key returns 409. 分片依赖只可指向前序任务，失败或取消阻断下游。 |
| POST /attempts/{id}/report | A running or retryable shard may report result.checkpoint up to 16384 serialized bytes. Its next attempt receives parameters.resume_checkpoint. 仅已验证身份、会话和代次的执行器可提交检查点，重试时由适配器恢复。 |
| POST /tasks/status | Optional nonnegative extensions.producer_epoch increases after producer restart. Within an epoch, extensions.sequence must increase. Old observations remain in the audit trail. 上报端重启后增加代次，旧代次或旧序号不会修改快照。无调度绑定的旧客户端可用更新的毫秒时间戳和重置为 1 的序号标记重启。 |
| GET /tasks/status | By default scoped to the caller. Admin app=* includes all apps. Filter current state or algorithm_id. Start cursor=0, limit=1–200 (default 50), pass next_cursor until a short page. 查询当前快照，健康变化可由时间触发，须周期性从零刷新。RUNNING 连续三个周期无上报时为 WORKER_LOST，节点心跳超过 12 秒为 NODE_LOST。未配置周期按 30 秒计算。 |
| Node and executor settings / 节点和执行器 | execution_lanes 1–32, default 1. Agent lanes defaults to 1. max_concurrency 0 inherits the node limit. codec_slots, npu_slots and input_bandwidth_mbps default to 0. 候选节点需上报执行器健康，设备和带宽预算按节点分别核算。 |
| Errors / 错误 | 422 INPUT_NOT_REACHABLE or STREAM_RESTART_NOT_SUPPORTED requires correcting the source nodes or executor settings. 429 WAIT_RESOURCE_OR_NODE means wait for a healthy candidate with sufficient capacity. 输入节点或重试设置错误时修正请求，无候选资源时等待后重试。 |

A failed inference probe displays the failure instead of a green running badge. For automatic recovery, stop an idle deployment and choose Edit → Restart policy → Unless manually stopped, then start it. 手动停止会终止自动恢复。修改策略前确认没有在途请求。该显示调整沿用原有部署接口和状态字段。


#### 通用任务管理 / General task management

在「资源与任务 → 任务管理」点击状态、应用或节点筛选已加载任务，选择任务名称查看事件和执行记录。按状态取消、重试或删除已停止的记录。「状态与统计」分开展示业务上报与近 24 小时的执行统计。仅上报不会创建任务。转写、索引、视觉等任务都可接入，执行需要已登记的执行器。打开「API 文档 → 任务调度与状态上报」查看接入示例、权限和错误处理。接口与权限不变。

In Resources & Tasks → Task management, filter loaded jobs by status, app or node. Select a name to inspect events and attempts. Cancel, retry or delete stopped records as permitted by state. Status & statistics separates business reports from 24-hour execution statistics. Reporting alone does not submit work. Transcription, indexing and vision jobs all use registered executors. Open API docs → Task scheduling and status reports for examples, permissions and troubleshooting. API contracts and permissions are unchanged.

### 模型与上游 → 调用方式 / Models & Providers → API usage

- 局域网 Key 直连 / Direct LAN key — `http://<vos-host>:<gateway-port>/v1` (default 22888). Use a personal key or an authorized model key on a trusted network. 在可信网络将个人 Key 或对应模型 Key 设为 `API_KEY`。无需 VOS 登录。直连网关仍执行调度准入。Direct gateway access still enforces scheduling.
- 局域网 VOS 登录 / VOS login — POST JSON to the VOS origin at `/v1000/user/login` with string fields `username`, `password`, `application: "nas"`. Use the returned `data.access_token` as a Bearer token for `/api/com.ictrek.v-scheduler/v1`. 通过可信 HTTPS 地址登录 VOS，取返回值作为令牌。已有有效令牌时可跳过登录。Skip login with an existing token.
- VOS 内部 / Inside VOS — `http://v-scheduler:8080/v1` on the container network. 容器内使用 VOS 令牌或已授权的 Key。Use a VOS token or authorized key. V-Voice 专用远端转写接口仅接受 VOS 用户令牌。The dedicated remote V-Voice transcription route requires a VOS user token.

使用弹窗生成的原生模型 ID 和 X-VRouter-Upstream，不要混用不同来源的凭据。Use the generated native model ID and X-VRouter-Upstream header together. For example / 例如

```sh
curl --fail-with-body -sS 'http://<vos-host>:22888/v1/embeddings' \
  -H "Authorization: Bearer $API_KEY" -H 'X-VRouter-Upstream: app-ml-server' \
  -H 'Content-Type: application/json' -d '{"model":"qwen3-embedding-0.6b","input":"Example text"}'
```

本机 ML Server 经安装、服务和容量检查后自动建立模型绑定，初始预留 4096 MiB 内存，独立 GPU 另预留 4096 MiB 显存。统一内存不重复计算。管理员自定义调度配置优先。503 的 SCHEDULER_BINDING_MISSING、SCHEDULER_BINDING_INVALID 和 MODEL_BINDING_PENDING 均发生在准入前，请检查节点心跳、资源预算和执行器。调用方应保留 error.code、error.message 与 X-Request-ID。网关默认不等待，已认证调用方可设置 X-VScheduler-Queue-Wait-Seconds（整数 0–300 秒）。试聊等待上限 120 秒，排队时显示序号和原因。QUEUE_FULL 表示未入队，QUEUE_TIMEOUT 表示等待超时。

Local ML Server bindings require verified installation, service identity and node capacity. The initial estimate reserves 4096 MiB RAM and, on discrete GPUs, 4096 MiB VRAM. Unified memory counts once. Explicit scheduler configuration takes precedence. HTTP 503 SCHEDULER_BINDING_MISSING, SCHEDULER_BINDING_INVALID and MODEL_BINDING_PENDING occur before admission. Check node heartbeat, resource budget and executor. Retain error.code, error.message and X-Request-ID. The gateway defaults to no wait. Authenticated callers may set X-VScheduler-Queue-Wait-Seconds (integer 0–300). The playground waits up to 120 seconds and shows queue position and reason. QUEUE_FULL rejects entry. QUEUE_TIMEOUT ends the wait.

## 推理部署的阶段节点顺序

在「推理部署 → 部署列表」新建或编辑已停止的部署。选择卡片版本，展开「高级设置 → 阶段节点顺序」，把 pre-start 设为「全部节点并行」，保存后启动。在「详情 → 运行与步骤」查看各节点日志。选择「跟随卡片」可恢复该阶段的默认值。仅显示卡片声明的脚本。若没有该选项，请检查卡片和调度器是否支持。

适用于各节点独立切分权重、分别写入不同文件的场景。parallel 并发下发同一阶段脚本，不保证同一时刻开始。所有节点执行结束才继续。启动阶段失败节点最多再试一次，仍失败则中止启动。停止阶段记录失败并继续清理，探活汇总各节点结果。原有超时不变。工作节点依赖主节点产物或多节点写同一文件时，请保持串行。

卡片 manifest 示例

```yaml
lifecycle-order:
  pre-start: parallel
  start: worker-first-reverse
```

VOS 管理员使用 Authorization: Bearer <VOS_TOKEN>。VOS 基址 /api/com.ictrek.v-scheduler/scheduler/api/v1，网关基址 /scheduler/api/v1。{id} 替换为部署 ID。POST 创建时在原有 JSON 请求中添加 lifecycle_order。PUT 编辑已停止或失败且不在停止中的部署。Content-Type: application/json。

POST /inference/runtime/deployments · PUT /inference/runtime/deployments/{id} · GET /inference/runtime/deployments · GET /inference/runtime/deployments/{id}

lifecycle_order 是可选的阶段到字符串的映射。部署覆盖优先于卡片顶层 lifecycle-order，其次为 head-first（主节点先，工作节点按配置顺序）。worker-first 和 worker-first-reverse 分别按工作节点 rank 升序和降序执行，主节点最后。parallel 包含主节点和所有工作节点。未声明脚本的阶段不执行。创建时省略表示跟随卡片。PUT 省略或 null 保留覆盖，传对象整体替换，{} 清空。

init-env, fetch-data, pre-start, start, wait-ready, health-probe, pre-stop, stop, cleanup-data, teardown-env

PUT 请求示例

```json
{"lifecycle_order":{"pre-start":"parallel"}}
```

成功时 HTTP 200、code=0。创建、编辑和详情的 data.lifecycle_order 仅返回覆盖值，列表见 data.data[].lifecycle_order。业务失败仍为 HTTP 200，检查 code 和 msg。20725 表示未知部署阶段或非法顺序，20720 表示当前状态不可编辑。字段类型错误可返回 HTTP 422。保存不启动脚本。

## 备份与恢复 / Backup and restore

创建备份时，口令下方的两项可分别点击文字切换。「包含上游凭据」控制模型上游的 API Key 等认证信息，「包含节点登录密码和私钥」控制节点登录凭据。两项默认勾选。计算代理注册记录随节点配置备份。升级自动保留已识别的 compute agents 迁移和注册记录，无需删除数据库历史。备份接口参数保持不变。

Under the password fields, click either label to toggle it independently. Include upstream credentials covers provider API keys. Include node passwords and private keys covers node logins. Both default to on. Node backups include compute agent registrations. Upgrades preserve recognized compute agents migration history and registrations automatically. The backup API parameters are unchanged.

| Method | Path | 用途 / Purpose |
|---|---|---|
| GET | `/backups` | 每秒查询一次。folder 留空使用应用暂存区，公共目录填返回的卷 ID 加 /V-Scheduler。保留最近 16 个任务，重启清空进度。done 和 total 为字节，total 为 0 时显示活动进度。 Poll every second. Empty folder selects private staging. For a public subfolder use a returned volume ID followed by /V-Scheduler. Latest 16 jobs in memory. done and total count bytes. Zero total indicates an indeterminate operation. |
| POST | `/backups` | backup 指定至少 12 字符的 password，weights 和 images 各选 reference 记录来源或 bundle 打包，节点和上游凭据默认包含。export 指定 model 完整 ID 导出未加密 TAR。upload 创建上传会话。restore 传可信包 file、口令、confirm=true 和两类资源的恢复模式，archive 包内优先、缺失联网，online 强制联网，skip 跳过，host 仅镜像可用。先停止任务，按返回的 id 查询，恢复后重启应用。 backup requires password (12+ characters) and reference or bundle for both assets. Both credential switches default to true. export needs model ID and writes an unencrypted TAR. upload creates a session. restore requires a trusted .vsb file, password, confirm=true and archive (download missing), online (ignore embedded files), skip or host (images only). Stop workloads first. Poll the returned id. Restart after restoring. |
| PUT | `/backups/{id}` | id 为上传 UUID，offset 从 0 开始按返回的偏移量顺序追加，每块最多 4 MiB，最后一块传 finish=true 得到 file。无整包大小和总时长限制。 Use upload UUID and exact offset from zero. Send up to 4 MiB per PUT, finish=true on the last chunk. No overall limit. Use returned file for restore. |
| GET | `/backups/{id}` | id 使用含扩展名的文件名，公共目录另传 folder，支持 Range 分段下载和 206 响应。 Use the file name including extension and optional folder. Supports Range and 206 partial content. |
| DELETE | `/backups/{id}` | 仅删除应用暂存区内 UUID 命名的 .vsb、.tar 或 .part，公共目录文件请在文件管理中删除。 Use the staged UUID file name including .vsb, .tar or .part. Public files are excluded. |

## SSH 会话管理

在「推理部署 → 节点监控」测试 SSH 连接。上传脚本时，同一连接依次完成权限检查、暂存、安装和清理。日志流取消或转发结束后，节点管理服务会释放专用会话。节点断连后，请先重新测试连接，再重试失败的操作。API 路径、权限和参数不变。

## Image Studio SSH Agent

Image Studio 的 SSH 后端由调度器自动邀请、启动和批准计算 Agent。同一目标共用一个 Agent。通过 GET /backend-deployments/{id} 查看 compute_agent，待后端 running 且 Agent ready 再登记模型。遇到 409 BACKEND_EXECUTOR_TARGET_NOT_READY 时保留已验证的 transfer_id，等就绪后重试。手动邀请仍需管理员批准，撤销后不会自动重新批准。

部署列表与详情的 compute_agent 未接入时为 null，否则包含 node_id、source（auto 或 manual）、state 和可空的 last_error。deploying 为部署中，waiting 等待注册，pending 待人工批准，approved 待有效心跳，ready 可调度，failed 请检查错误。管理员通过 GET /management 的 compute_agents 查看最近 100 条自动接入记录及 target_id、retry_at、updated_at。

## 阿里云 Token Plan 图片生成与编辑

qwen-image-3.0-pro · wan2.7-image · wan2.7-image-pro · qwen-image-2.0 · qwen-image-2.0-pro

在「模型与上游」添加云端上游，原生 Provider 选 Qwen Token Plan CN，保留默认地址并填写套餐 Key。已有上游请重新获取模型列表，勾选图片模型并保存。从「调用方式」复制实际模型名。目录仅供选择，权限以套餐为准。

选择中国内地 Token Plan，填写套餐专用 Key。图片模型的联通测试会生成一张图片并消耗额度。千问 2.0 系列需要团队版。

用有模型权限的网关 Key 作为 Bearer 凭据，套餐 Key 仅填在上游。生成和编辑都要传 model 和非空 prompt。编辑支持 image 或 images 传网址、图片 Data URI 或其数组，也可用 multipart/form-data 重复上传 image 或 image[]。整个请求最多 32 MiB。

可选 size 支持 1024x1024、1024*1024 或 auto。n、seed、watermark、prompt_extend、negative_prompt 等可选参数也可写入 parameters 对象，顶层同名值优先。未填按模型默认值处理。同步返回 data[].url，请及时下载。仅支持 URL 输出，不支持流式或遮罩。

400 检查提示词、参考图和模型参数，401/403 核对网关权限和套餐，413 缩小文件，429 等待额度恢复，502/504 先核实上游结果再重试，避免重复扣费。

推理部署 → 节点监控 → 节点详情中可切换时间范围，查看各指标的最新采样值与趋势。不同磁盘、网卡用同色圆点和曲线对应。在图内滚动查看其余挂载点和读数。各图独立缩放，时间跨度按实际采样计算，监控 API 不变。

```http
POST /v1/images/generations
{"model":"UPSTREAM/qwen-image-3.0-pro","prompt":"A mountain at sunrise","size":"1024x1024","n":1}
POST /v1/images/edits
{"model":"UPSTREAM/wan2.7-image","prompt":"Change the sky to sunset","image":"https://example.org/input.png"}
```

[Token Plan](https://docs.bailian.console.aliyun.com/zh/model-studio/token-plan-image-generation)

## TensorFold / SGLang

推理部署 → 部署列表 → 部署详情 → 推理指标。TensorFold 和 SGLang 需在主执行节点的服务端口开放 /metrics，SGLang 启动时加 --enable-metrics。运行中未识别的部署会自动重试。选择时间范围查看队列、输入输出吞吐和累计 Token。累计量包含直连流量，引擎重启后重新计数。TensorFold 另显示上下文、会话表和近 5 分钟首 Token、排队、预填充、解码平均耗时。无请求时均值留空。SGLang 按后端提供的直方图显示分位数。TensorFold 的 /metrics 返回 401 或 403 时，控制器会用该部署的 API Key 重试。直采数值默认每分钟保存一次，保留七天。Prometheus 不可用时可查看直采数据，active 也可表示直采成功。吞吐至少需要两次采样。若仍无数据，请检查主节点端口和部署密钥。接口路径和权限不变。在部署详情右上角点「参数详情」，按名称和值只读查看当前保存的卡片参数、额外环境变量和执行顺序。敏感值以圆点遮盖。此列表来自 GET /inference/runtime/deployments/{id} 的 configs、extra_env、lifecycle_order，不包含进程自行设置的默认值。

模型与上游 → 速度趋势按网关流式请求统计。部署注册或自动发现的聊天及文本补全流默认请求 stream_options.include_usage=true，显式 false 保留。用量取响应 usage，首 Token 后的速度为（输出 Token 数减一）除以首末输出间隔秒数。未报告用量或输出不足时不推算速度。直连流量不计入个人用量。

管理员通过 VOS 同源 /api/com.ictrek.v-scheduler/scheduler/api/v1 或直连 /scheduler/api/v1，带 Authorization: Bearer 及 VOS 令牌，GET /inference/runtime/deployments/{id}/metrics?range=15m。将 {id} 替换为部署 ID。无请求体。range 可选 15m、1h（默认）、6h、24h、7d 或 custom（指定 Unix 秒 start 和 end，结束须晚于开始）。step 为正整数秒，默认区间秒数除以 300 取整，至少 15 秒。JSON 数据含 deployment_id、engine（tensorfold、sglang、vllm、comfyui、unknown 或空）、engine_version、supported、active、instance、last_sample（Unix 秒）、range、start、end、step 和 groups。每组含 key、name、unit、source、category 和 series，每条含 labels 及 points 数组，点为 [Unix 秒, 数值]。无采样时 last_sample 为空，无目标时 instance 为空。active=false 仍可查看历史。supported=false 时 groups 为空。20736 请检查 Prometheus 连接及采集目标。

## 内网冷启动 / Offline startup

推理部署 → 部署列表。断电重启前请确认内网 VOS、数据库、Temporal、节点、镜像和权重可用。节点服务初始化后，调度器通过内网直连 VOS 核对旧版 ModelInfer 状态。核对失败会自动重试，旧版仍在运行时不会接管。

若会话恢复提示持续出现，核对 VOS 主机和电脑日期、时间。纯内网可配置内网 NTP 并检查硬件时钟。校时后重新登录 VOS，点“重试连接”。认证失败不代表模型已停止，请先检查部署状态。

管理员 GET /inference/runtime/health，VOS 前缀 /api/com.ictrek.v-scheduler/scheduler/api/v1，直连 /scheduler/api/v1，带 Authorization: Bearer <VOS令牌>，无参数或请求体。200 JSON data 含 enabled、ready（布尔值）。两者为 true 时 phase=ready，version 为字符串或 null。两者为 false 时 phase 为 disabled（未启用）、waiting_nodes（节点初始化）、waiting_vos（检查 VOS 失败）、legacy_owner（旧版占用）、waiting_takeover（旧版已停，需导入或启用接管）或 retrying（重启等待）。401 重新登录，403 检查管理员权限，503 INFERENCE_RUNTIME_UNAVAILABLE 表示进程尚未通过健康检查，请稍后重试。

## 部署参数与指标 / Deployment parameters and metrics

推理部署 → 部署列表 → 编辑 → 卡片参数。展开后可按字段名称修改数字和文本，开关集中在末尾。输入时可以在数字中间插入或删除字符。检查参数后保存，放弃修改请关闭对话框。

在部署详情 → 推理指标选择时间范围，点击“历史采样”固定快照。勾选表头指标，按本地时间选起点和终点，图表随选择更新。重置选择显示全部，点“返回实时”恢复刷新。历史范围取决于监控端保留的数据。vLLM 和 SGLang 的延迟分位数按每个采样点前 5 分钟的请求汇总。时间范围控制图表跨度。空闲时仍可能有延迟值，运行请求数反映当前并发。最新采样缺失时显示短横线，历史曲线在缺失处断开。

卡片参数布局和指标展示仅涉及界面，部署配置与指标 API 保持不变。读取时按 start、end、step 定位最后一个查询点。缺失值或 null 不表示零，active 为 false 时只参考历史数据。

## 从 SSH 节点导入镜像

`/api/com.ictrek.v-scheduler/scheduler/api/v1/image-hub/runtime` · `Authorization: Bearer <VOS_TOKEN>`

镜像仓库 → 来源节点镜像。选择主节点或在「推理部署 → 节点监控」登记的 SSH 节点，搜索镜像名，点击「导入」。同名标签内容不同需确认「更新导入」，已同步和无法比较的标签不可覆盖。主节点本机需开启宿主机访问与 host PID 模式。远程导入需内置推理服务、SSH 和 Docker 管理权限。主节点暂存一份归档，任务结束自动清理。

VOS 管理员 GET /registry/image-sources 无参数，data 为 SSH 节点数组，id、name、host、status 均为字符串。GET /registry/host-images 可选查询参数 node_id（26 位节点 ID，省略为本机）。data.enabled 为布尔值，items 为数组。POST /registry/host-images/import 传 JSON，原样提交 reference（标签全名）、id（sha256 镜像 ID）、registry_id（仓库配置摘要，新标签省略或 null）和同一个 node_id（本机省略）。size 为字节数。state 为 new、updated、current 或 protected，仅前两种允许导入。返回 data.task_id。GET /tasks/{id} 查看进度，POST /tasks/{id}/cancel 停止。远程导入无总时限，SSH 连续 300 秒无输出中止，不自动重试。HTTP 200 时检查 code，0 成功，20801 刷新列表重选，20806 检查 SSH、sudo、Docker 和主节点磁盘。

镜像仓库 → 访问指南。填写镜像名和标签。仓库仅监听本机时在其他节点执行默认 SSH 隧道命令，需能登录主节点并允许 TCP 转发。用户名不同可先运行 export IH_SSH_TARGET=user@host。主机本地执行请切换到「主节点本机」。image-hub.sh list 列出当前 Docker 镜像。

`POST /registry/host-images/import` · `{"node_id":"<node_id>","reference":"alpine:latest","id":"sha256:<digest>","registry_id":null}`

节点管理的只读集群发现兼容新旧 VOS。未配置外部清单且平台集群状态接口返回 404 时，改读内置集群管理服务，不转发用户凭据。服务未开启或不可用时，集群清单显示不可用，仍可按 SSH 登记节点。权限拒绝不会触发回退。GET /nodes 的管理员权限及请求、响应格式不变。

## 新版 VOS 的个人 Key 与节点监控

在顶部「API Key」创建个人 Key，保存只显示一次的密钥，用 Bearer 请求 GET /v1/models 选择可用模型。旧 Key 无需重建。管理操作仍使用 VOS 登录，撤销后旧 Key 失效。节点管理的本机设备指标需授予 platform:monitor:read。如设备已设置应用权限覆盖，请在原有授权中补上这项只读权限。

GET、POST /api/v1/api-keys 和 DELETE /api/v1/api-keys/{id} 的请求与响应保持不变。VOS 拒绝用户列表查询时，网关分页查询 /v1000/user/selector，按用户 ID 核实账号仍启用且未删除。该路径不授予管理员权限，也不能证明 Auto 专用 Key 等要求的管理员身份。账号不存在或 Key 已撤销返回 401，身份服务不可用返回 503。无需授予用户管理权限。

## 按列选择部署镜像

进入「推理部署 → 部署列表」，新建部署或编辑已停止的部署。选择卡片版本、执行节点和主节点，调整卡片参数。在「高级设置 → 权重、镜像与环境覆盖」点击「查看同列镜像版本」。核对镜像、权重与节点架构后保存。修改仅作用于该部署，原卡片保持不变。与原镜像一致的默认镜像参数会同步切换，手动修改的值保留。离线时可手填镜像覆盖 JSON。

GET /api/com.ictrek.v-scheduler/scheduler/api/v1/inference/images/catalog 使用 VOS Bearer 登录，无请求参数。响应 data.items[] 的 versions 为当前列所有有效日期下去重的完整镜像引用字符串数组，顶层列表仍按列展示最新日期的标签。仅在原始镜像完整地址唯一匹配一列时提供同列候选，重复归属、无匹配、查询失败均不自动替换。查看版本不会拉取镜像。保存沿用部署的 images_override、configs 字段，选择历史版本前应确认目标节点已预置或可获得镜像。

## 推理部署页面的会话恢复

在「推理部署」遇到会话中断时，保留当前页面，等 VOS 恢复登录。回到该标签页或网络恢复时，应用会重新检查连接。部署列表和详情会继续读取，已填写的表单、展开的步骤和日志阅读位置会保留。保存、启动或删除遇到认证失败时，请核对当前状态后再提交。若提示一直存在，请打开「诊断日志」核对事件和阶段。

VOS 授权页的「90 天内不再询问」只记住当前浏览器、账号和应用的授权选择。访问令牌仍会过期。浏览器在 HTTP 401 后尝试续期并重试读取，不自动重发部署写入。接口路径、权限、参数及响应格式不变。

## VOS 分享调用 / Calling shared models

在「模型与上游」对单个模型开启「分享到 VOS」，点「如何调用」查看状态及命令。分享默认关闭，会消耗设备资源或上游额度。设备全部绑定账户默认可见，可在 VOS 服务限制用户和组。V-Scheduler 使用应用身份注册，无需另登录 Console。ModelInfer 部署需启用网关注册（默认开启），待健康并注册成功后，在 modelinfer 分组手动开启分享。服务接口不单独分享。优先使用 Token Mesh，在 https://token.ictrek.com/#/plaza 的设备模型按服务 ID 启用，在 https://token.ictrek.com/#/console/keys 创建 API Key，模型白名单留空（否则报 20912），设置有效期和配额。复制示例到 Bash，输入平台 Key。POST https://token.ictrek.com/v1/chat/completions 使用 Authorization: Bearer $MESH_KEY 和 JSON 字段 model（默认 vos:设备ID:服务UUID前8位:模型ID，以「我的模型」为准）、messages（对话消息数组）。对话和生图可到 https://token.ictrek.com/#/console/playground 选择模型和 Key 测试。语音、视频和自定义协议请用 Console 代理。公网代理为 https://proxy.ictrek.com:443，Console 未返回 proxy-url 时也可使用。用已绑定账号在 https://console.ictrek.com/console/profile/tokens 新建个人访问令牌，名称 v-scheduler-test，权限选 0 项，测试选 1 天，立即复制。打开 https://console.ictrek.com/console/services 按服务 ID 搜索，详情 → 配置 → api-key 即服务 Key。在「如何调用」先复制检查连接命令，再按需复制单个接口命令，在 Bash 终端依次输入 PAT 和服务 Key。语音转写需在当前目录提供 audio.wav。代理头 Proxy-Authorization: Bearer $CONSOLE_PAT，服务头 Authorization: Bearer $SERVICE_KEY。407 检查 PAT，401 重新获取服务 Key。分享 API 不变。

In Models & Upstreams, turn on Share via VOS for one model and select How to call for status and commands. Sharing is off by default and consumes device resources or upstream quota. All linked device accounts have access by default. Restrict users and groups in VOS Services. Registration uses the app identity. No Console login in V-Scheduler is required. For ModelInfer deployments, enable gateway registration (on by default). Once healthy and registered, enable sharing manually in the modelinfer group. Service endpoints cannot be shared separately. Start with Token Mesh. Enable the device model by service ID at https://token.ictrek.com/#/plaza and create an API key at https://token.ictrek.com/#/console/keys with an empty model whitelist (otherwise 20912), expiry and quota. Run the copied example in Bash and enter the platform key. POST https://token.ictrek.com/v1/chat/completions uses Authorization: Bearer $MESH_KEY with JSON fields model (default vos:device:shortUUID:modelID using the first eight UUID characters, verify in My Models) and messages (chat message array). Select the model and key at https://token.ictrek.com/#/console/playground for chat or image generation. Use the Console proxy for audio, video and custom protocols. Use https://proxy.ictrek.com:443 even when Console omits proxy-url. Sign in with your linked account at https://console.ictrek.com/console/profile/tokens and create a personal access token named v-scheduler-test with no permissions and a one-day lifetime for testing. Copy it immediately. At https://console.ictrek.com/console/services search by service ID and copy api-key from Details → Configuration. In How to call, copy the connection test, then an individual endpoint example. Run in Bash and enter the PAT and service key in order. For transcription place audio.wav in the current directory. Use Proxy-Authorization: Bearer $CONSOLE_PAT for the proxy and Authorization: Bearer $SERVICE_KEY for the service. Check the PAT for 407 and retrieve the service key again for 401. The sharing API is unchanged.

推理部署读取存储卷和 NFS 共享时需要应用权限 `platform:storage:manage`。该权限也允许管理存储。若部署列表提示 10002，请检查 VOS 中应用的生效权限。查看列表不会修改存储配置。模型调用 API 不变。

`POST /api/v1/registrations` — 模型卡片自动注册和手动重试使用应用身份，不提交仅管理员可设置的 scheduler 字段。部署接口和调用模型名不变。
