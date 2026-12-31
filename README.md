# V-Scheduler · 资源调度

## 在线模型卡片 / Online model cards

在「推理部署 → 模型卡片」切换本地卡片和在线卡片。在线卡片默认显示最多三行简介，点「展开详情」查看完整说明、权重和镜像地址。无需展开即可选择版本。在线和本地卡片、部署列表及详情按模型家族显示图标。模型标签优先，其次按权重、卡片 ID 和名称识别。NVIDIA 硬件标签不代表 Nemotron。未识别时使用通用图标。API 字段不变，family 返回校正后的家族。选择可信仓库，搜索名称、ID 或权重，打开「版本与下载」，核对清单后选择版本，点击「下载并登记」。回到本地卡片确认版本。只下载卡片与脚本，不下载镜像或权重，也不会启动或替换部署。部署 DeepSeek-V4.1-Flash-1214 原生四节点卡片时，转换工具目录留空或沿用 /opt/ds41f/bin，调度器会向各节点分发并校验四个 ARM64 工具，已校验的副本可复用。自定义绝对路径仍使用节点预装工具。首次转换每节点至少预留 130 GiB。若分发失败（20723），检查节点目录权限、空间和文件摘要后重试。API 路径和字段不变。

In Inference Deployment → Model cards, switch between Local cards and Online cards. Online cards show up to three lines. Show details reveals the full description, weights and image references. You can select a version without expanding the card. Online and local cards, deployments and details use the model family icon. Model tags take precedence over weights, card ID and name. NVIDIA hardware tags do not imply Nemotron. Unknown families use a generic icon. The API schema is unchanged and family returns the corrected value. Select a trusted repository, search by name, ID or weights, open Versions & downloads, inspect the manifest, select a version and choose Download and register. Verify the version in Local cards. Only the card and its scripts are downloaded. Images, weights and deployments are unchanged. For native four-node DeepSeek-V4.1-Flash-1214 deployments, leave the conversion tool directory blank or keep /opt/ds41f/bin. The scheduler distributes four ARM64 tools to each node, checks their hashes and reuses verified copies. Other absolute paths use preinstalled tools. Reserve 130 GiB per node for initial conversion. For distribution error 20723, check directory permissions, space and checksums before retrying. API paths and fields are unchanged.

只有一个可用仓库时自动使用该仓库，多个仓库时可切换。用户界面隐藏来源管理，已有配置和接口保留。内置来源直连资产平台 HTTP。自定义来源支持 HTTP 和 HTTPS。仅在可信网络使用 HTTP。断网可用本地卡片。新建部署时选择本地版本，调整节点和参数，镜像仅在同一列内切换。VOS 同账号续期无需刷新页面。提交被拒后先核对结果，再手动重试。

A single active repository is selected automatically. With multiple repositories you can switch between them. Source management is hidden in the UI. Existing settings and APIs are preserved. The built-in source connects directly to the asset platform over HTTP. Custom sources support HTTP and HTTPS. Use HTTP only on trusted networks. Local cards work offline. When creating a deployment, choose the local version, edit nodes and parameters, and switch images only within the same column. Same-account VOS renewal requires no page reload. Check the result before manually retrying a rejected write.

沿用 VOS 管理会话和原有接口。读取来源后用来源 ID 查询卡片，按卡片 ID 和版本登记。成功返回本地记录。已登记的同版本直接返回原记录。校验失败时检查包摘要和清单，禁止使用未审核脚本。

Use the existing VOS management session and endpoints. List sources, query cards by source ID, then register by card ID and version. Success returns the local record. A matching installed version returns the existing record. On validation failure, check the digest and manifest. Do not use unreviewed scripts.

内置来源直接读取 `http://117.139.166.210:18090/repository/model-card-prod/index.yml`，无需 GitHub、SSH 隧道或登录凭据。升级自动迁移原内置地址并保留停用状态。可用 MODELINFER_PLAZA_SERVER 配置其他来源。API 路径和认证不变。HTTP 不能验证服务端身份，下载前请独立核对受信任的发布摘要。

The built-in catalog reads `http://117.139.166.210:18090/repository/model-card-prod/index.yml` directly without GitHub, SSH tunnels or credentials. Upgrades migrate the previous built-in URL and preserve its disabled state. MODELINFER_PLAZA_SERVER can supply a custom source. API routes and authentication are unchanged. HTTP cannot authenticate the server. Verify published digests independently before use.

```text
/api/com.ictrek.v-scheduler/scheduler/api/v1/inference/runtime/plaza
GET /sources
GET /sources/{id}/cards?page_num=1&page_size=20&registered_only=false&refresh=true
POST /models  Content-Type: application/json
{"source_id":"SOURCE_ID","model_id":"com.ictrek.example","version":"1.0.0"}
```

## ModelInfer 模型 Key

在「模型与上游」选择自动发现的 ModelInfer 模型，用当前 VOS 管理员会话管理模型 Key。目录受限时会核对活跃账号和当前管理员身份。个人 Key 不从账号选择器继承管理员权限。部署下线后原 Key 保留绑定，不会自动转给新部署。遇到 403 请重新登录并确认角色，遇到 404 请核对上游和模型。

In Models & Upstreams, select a discovered ModelInfer model and manage its keys with a current VOS administrator session. With limited directory access, V-Scheduler checks both the active account and its current administrator role. Personal keys do not inherit administrator privileges from the account selector. Keys stay bound to offline deployments and never move automatically. For 403, sign in again and verify your role. For 404, check the upstream and model.

`GET / POST / PUT / DELETE /api/v1/models/access-key` — 请求与响应格式不变。Request and response formats are unchanged.

## 离线启动

冷启动时，Docker 会自动重建 V-Scheduler 的临时运行目录。用本机浏览器访问 https://127.0.0.1:1180，登录 VOS 后从应用抽屉打开 V-Scheduler。

安装完成且对应镜像已在本机后，断网开机或重启应用会复用本地镜像，无需连接外网镜像仓库。直连显示器可从本机 VOS 打开 V-Scheduler；物理网卡没有局域网 IP 不影响本机界面。PGV 等本地依赖仍需就绪；云端模型、远程节点及尚未下载的镜像或权重需要相应网络。首次安装和升级须先准备目标版本镜像。此启动修复不改变 Scheduler API 的路径、鉴权或请求响应。


打开「节点管理 → 节点概览」查看主节点和 SSH 节点。绿色表示在线，橙色表示准备或电源操作进行中，红色表示离线或关机。管理员可在推理运行时就绪时对在线节点执行关机或重启，确认前请核对节点名称和地址。主节点关机会中断调度。有任务时先停止任务，不会自动强制关机。展开「更多」查看权重来源、编辑连接、验证容器运行或移除 SSH 节点。未绑定 SSH 的成员默认折叠。审批和事件在「节点与权限」，应用授权在「应用统一接入」。沿用现有节点查询和电源 API。

在「推理部署 → 节点监控」查看列表或节点详情。绿色表示已开机且在线，橙色表示正在检测连接、关机或重启，红色表示离线或已关机。离线也可能是网络中断。只有在线节点可点「关机」或「重启」。指令下发后等待下一次连接检测，恢复网络或开机后可点「测试连接」更新状态。颜色和按钮限制仅用于界面，节点查询和电源 API 不变。

「推理部署 → 节点监控 / 创建部署 / 推理镜像」显示「主节点（本机）」及其可用状态。开启宿主机执行权限的 VOS 实例启动后自动发现并登记本机。未登记时，节点监控也显示主节点行并计入节点总数；权限关闭时，行内显示不可操作原因。资源与任务标识内置本机 Agent。分节点后端面向远程节点。 [推理部署和节点 API](docs/inference-migration.md)

**Inference deployments → Node monitoring / New deployment / Inference images** shows **Primary node (this host)** and its availability. VOS instances with host execution enabled detect and register the primary automatically at startup. Node monitoring displays the primary as a counted table row even before registration. When host execution is disabled, the row explains why local operations are unavailable. Resources and tasks identifies the embedded local Agent. Remote backend deployment targets remote nodes.

在「节点管理 → 分节点后端」一步部署并接入目标节点的三个独立 Ollama 角色，从目标下载、只读共享或 SSH 复制准备权重。三种方式共用任务列表，失败后在原任务上点击「续传权重」。节点模型通过主网关调用。

在「节点管理 → 分节点后端」选择另一台机器，统一部署后端。部署过程自动准备所需镜像，显示就绪后即可管理权重和模型。若复用目标 Model Hub，请在节点设置中核对实际硬件 Profile 和权重目录。

Under **Node Management → Remote Node Backends**, choose a different host and deploy the backend as a group. Deployment prepares its images automatically. Once the node is ready, manage its weights and models. For target Model Hub reuse, check the hardware Profile and weights in the node settings. [分节点开发与接入 / Remote backend integration](docs/remote-ollama.md)

在「节点管理」查看已授权副节点的心跳和资源采样。应用会随控制器启动已托管的副节点 Agent，进程退出后自动重启，网络恢复后沿用原会话重连。心跳超过 12 秒未更新时暂停新调度。若持续离线，请检查两端应用、网络和节点授权。已撤销的节点不会自动获准。GET /api/v1/nodes 的 heartbeat 和 report.observed_at 分别表示心跳和资源采样时间，接口和权限不变。

In Node Management, check the heartbeat and resource sample for each approved worker. The controller starts managed peer agents, restarts exited processes and reconnects with the existing session after network recovery. New scheduling pauses after 12 seconds without a heartbeat. If a worker stays offline, check both apps, connectivity and node approval. Revoked nodes are never reapproved automatically. GET /api/v1/nodes returns the heartbeat time in heartbeat and the sample time in report.observed_at. APIs and permissions are unchanged.

已有独立 Agent 迁移一次即可。先确认任务已结束并停止原进程，管理员将原配置和同目录的 `journal.json`、`journal.identity.json`（权限 0600）挂载到目标机器的 V-Scheduler 镜像，使用该应用持久化的 `/config`，执行 `v-scheduler import-peer --config /source/agent.json`。保留原控制器地址和证书挂载，勿复制其他机器的凭据。已存在配对、未完成任务、身份不匹配时拒绝导入。后续升级保留 `/config/peer-agents`，无需独立容器。仅启用内置 Agent 的安装使用该目录。

For a one-time migration, drain and stop the old worker. Mount its private config and adjacent `journal.json` and `journal.identity.json` (0600) into the target Scheduler image with the installed app’s persistent `/config`. Run `v-scheduler import-peer --config /source/agent.json` as administrator. Keep the original controller URL and certificate mounts. Never reuse another host’s credentials. Existing pairings, unfinished tasks and mismatched identities are rejected. Embedded agents resume from `/config/peer-agents` across upgrades without a standalone container.

启动分节点 Ollama 模型后，主节点会自动按目标节点容量和权重大小登记资源预算。模型保持加载、权重标识匹配、目标节点调度心跳正常且绑定就绪后，才会出现在可调用目录和 Auto 候选中。停止模型或节点心跳中断后会自动撤出。

After starting an Ollama model on a remote node, the primary registers a resource budget using the target capacity and model weight size. The callable catalog and Auto candidates require the model to be loaded, its weight digest to match, the target node to have a current scheduler heartbeat, and the binding to be ready. Stopping the model or losing the node heartbeat withdraws it automatically.

分节点使用主节点 NFS 时，只显示共享权重和运行模型。变更节点设置后，若挂载方式待应用，在分节点后端选择「应用权重方式」。该操作保留权重，需等当前任务结束。For primary NFS the node shows shared weights and running models. After changing node settings, select **Apply weight mode** if the mount is pending. The operation preserves weights and requires an idle backend.

统一 OCR 接口 `POST /v1/ocr` 支持 PaddleOCR Serving、Immich ML Server 和显式声明 OCR 能力的 OpenAI 兼容视觉模型。上传图片时可填写目录模型 ID，或在「Auto 自动选型 → 文字识别（OCR）」配置候选后使用 `model=auto`。每种推理能力的候选独立配置。

The unified `POST /v1/ocr` API accepts an image and a catalog model ID or `model=auto`. Configure OCR candidates under **Auto routing → Text recognition (OCR)**. Each inference capability has a separate candidate list. The API supports PaddleOCR Serving, Immich ML Server and OpenAI-compatible vision backends configured for OCR. [接入与调用 / Setup and invocation](docs/ocr.md)

V-Lens 注册后可在同一图片 OCR 接口使用 `model=v-lens-auto`，由 V-Lens 执行级联选型。 After V-Lens self-registers, `model=v-lens-auto` invokes its OCR cascade through the same image OCR endpoint. [调用说明 / API usage](docs/ocr.md#v-lens-auto)

在「模型与上游」展开应用。「执行节点」按节点管理中的名称标注本机主节点和分节点。多节点部署逐个标注，无法确认的节点不标角色。模型 ID、路由和 API 参数不变。

In Models & Upstreams, expand the application. Execution node shows the configured name and role (Local primary or Worker) for each identified node. Unconfirmed roles are omitted. Model IDs, routing and API parameters stay unchanged.

打开「API 文档 → 应用接入 → 为接入应用指定执行节点」，在内置文档中查看目标节点部署、权重校验、模型登记以及指定节点执行的流程与请求示例。Scheduler API 契约保持一致。

Open **API Documentation → Application integration → Choose execution nodes for applications** for the built-in workflow and request examples for deployment, verified weights, model registration and execution on the chosen node. The Scheduler API contract is unchanged.

Jetson Orin 的 SenseVoice CUDA 文件转写支持 V-Voice 0.0.41 和 0.0.42。每个镜像分别匹配其目标节点校准。已有部署可继续运行，新部署使用当前应用安装包发布的对应 Profile 镜像。

语音模型自动绑定只在有已批准的对话模型时发送对话字段。仍使用旧版 ARM CPU 镜像的 V-Voice 可继续自动绑定已有的语音执行器，无需手工配置令牌。绑定 API 的身份、路由和字段约定保持兼容。

在「推理部署 → 部署列表」查看失败行下的错误原文。点部署名称进入详情，在「运行与步骤」查看失败节点、步骤及日志。自动刷新会保留各错误框的滚动位置和步骤日志的展开状态。启动失败后若系统自动清理成功，状态显示已停止，列表仍显示失败步骤的错误，详情默认定位到失败的启动记录。其他情况下默认跟随最近一次运行，手动选择历史运行后自动刷新保留选择。页面使用原有部署的 `last_error` 和运行、步骤的 `error`，API 与权限不变。

In Inference → Deployments, read the error below a failed deployment. Open its name and check Runs and steps for the failing node, step and logs. Auto-refresh preserves each error panel’s scroll position and keeps expanded step logs open. After automatic cleanup of a failed start, the stopped row retains the step error and details open the failed start. Otherwise refresh follows the latest run until you select a historical run. This uses the existing deployment `last_error` and run and step `error` fields without changing APIs or permissions.

在「推理部署」遇到会话中断时，保留当前页面，等 VOS 恢复登录。回到该标签页或网络恢复时，应用会重新检查连接。部署列表和详情会继续读取，已填写的表单、展开的步骤和日志阅读位置会保留。保存、启动或删除遇到认证失败时，请核对当前状态后再提交。若提示一直存在，请打开「诊断日志」核对事件和阶段。

VOS 授权页的「90 天内不再询问」只记住当前浏览器、账号和应用的授权选择。访问令牌仍会过期。浏览器在 HTTP 401 后尝试续期并重试读取，不自动重发部署写入。接口路径、权限、参数及响应格式不变。

## VOS 远程访问 / VOS remote access

从 VOS 应用抽屉打开 V-Scheduler。「API 文档」可直接打开。需要身份的远程页面经标准 VOS 授权后，同一浏览器的标签页可复用应用会话。VOS Projects 跨节点发现默认开启，部署仍需符合目标节点和权限条件。「推理部署 → 推理镜像」安装后即可从飞书 infer_images 读取最新目录。直连 VOS 时使用原有地址。通过带设备前缀的远程网址访问时，界面和浏览器 API 请求自动沿用该前缀。 如果旧版远程入口显示「使用 VOS 登录」，点击后在 VOS 授权窗口确认，再返回应用。

Open V-Scheduler from the VOS App Drawer. Its interface and browser API requests use the current device prefix when reached through a remote access URL.

## 界面语言 / Interface language

V-Scheduler 右上角语言菜单支持简体中文、繁體中文、English、日本語、한국어、Русский 和 Français。默认「跟随 VOS」。选择固定语言后会保存，重新选择「跟随 VOS」即可同步系统语言。语言偏好只影响界面，包括权重管理、推理部署与镜像仓库，API 契约保持原样。API 文档的接口说明提供中英文。

Use the language menu in the top right of V-Scheduler. The default **Follow VOS** tracks the system language. Choosing one of the seven languages saves a manual preference. Select **Follow VOS** again to resume syncing. Language settings apply to the interface, including Model Weights, Inference Deployments, and Image Registry. API contracts are the same in each language. The endpoint reference is available in Chinese and English.

「繁體中文」採用臺灣用語，涵蓋調度介面、模型閘道、權重管理、推理部署和映像檔儲存庫。

**Traditional Chinese** uses Taiwanese terminology across the scheduler, model gateway, Model Weights, Inference Deployments, and Image Registry.

## Model Hub 权重路径与应用接入 / Weight paths and application integration

在「权重管理 → 路径与应用接入」按来源查看模型 ID 和相对路径。节点管理的「分节点后端」中，「复用节点已有服务」表示接入目标节点已有的 V-Scheduler（`mode=existing`），撤销接入会保留该服务。「由本机部署」表示本机部署独立后端（`mode=managed`）。在「模型与上游」展开来源即可查看路由、测试模型或打开模型设置。窗口较窄时，模型按字段分行，操作位于模型下方。「权重管理 → 下载任务」中，蓝紫色进度条显示下载进度，速度和剩余时间仅在传输中且数值可用时显示。上述显示调整不改变接口或权限。

Under Model Weights → Paths and app integration, match the model ID to its relative path by source. In Node Management → Remote Node Backends, “Use existing node service” means the target already runs V-Scheduler (`mode=existing`). Disconnecting preserves that service. A managed backend (`mode=managed`) is deployed separately by this controller. Expand a source in Models & Providers to inspect routing, test a model or open its settings. Narrow views show each model’s actions below its fields. In Model Weights, download progress is shown in indigo. Speed and time estimates appear only for active transfers with available values. These presentation changes leave APIs and permissions unchanged.

主节点和分节点采用同一个 Model Hub 目录结构。Model Hub 容器以 `/data` 为根目录，Scheduler 为应用后端挂载时以 `/modelhub-shared` 为根目录。部署端可自行选择宿主机目录或 Docker 卷。使用相对于根目录的路径接入。

The primary and target nodes share a storage layout. The root is `/data` inside Model Hub and `/modelhub-shared` in a Scheduler-managed app backend. Host directories and Docker volumes can differ by node. Use paths relative to the appropriate root. [宿主机目录、NFS 挂载点和 Docker 卷 / Host directories, NFS mount points and Docker volumes](docs/model-weight-transfer.md#宿主机挂载--host-mounts)

| 来源 / Source | 模型 ID / Model ID | 相对路径 / Relative path |
| --- | --- | --- |
| Hugging Face | `hf://org/repo` | `export/hf/org/repo/current/<file>` |
| ModelScope | `ms://org/repo` | `export/ms/org/repo/current/<file>` |
| Ollama | `ollama://model:tag` | `ollama/models/manifests/<registry>/<namespace>/<model>/<tag>` 和 / and `ollama/models/blobs/<digest>` |

HF 和 ModelScope 的 `current` 指向 `snapshots/<revision>`。新任务可读取 `current`，要固定复现的任务使用经过校验的快照路径。Ollama 使用原生 manifest 和 blob 布局。目标直接下载、SSH 复制发布后均在目标 Model Hub 的对应分类下访问。共享挂载只提供权重目录。应用专用的复制回退使用该部署私有卷中的 `/data/weight-transfers/<transfer_id>/<file_id>/<basename>`。

HF and ModelScope publish `current` as a link to `snapshots/<revision>`. Resolve that link for new work and pin the verified snapshot for repeatable runs. Ollama uses its native manifests and blobs. After target downloads or SSH copies are published, use the same paths in the target Model Hub. The application-specific copy fallback uses `/data/weight-transfers/<transfer_id>/<file_id>/<basename>` in the deployment’s private volume.

主节点 NFS 可用时，分节点自动列出可访问的就绪共享模型。应用后端可直接读取 `/modelhub-shared`，并可通过部署通道请 worker 从共享生成清单。With the primary NFS mount available, remote nodes automatically list accessible, ready shared models. Application backends can read `/modelhub-shared` directly or request a worker-generated manifest through the deployment channel.

1. 在「节点管理 → SSH 算力节点」选「复用目标节点 Model Hub（无需 NFS）」。在目标机启动 Model Hub，按目录准备权重，再启动或停启应用后端。
2. 应用服务身份调用 `GET /managed-nodes` 读取配置，调用 `GET /backend-deployments/{id}/model-hub` 核对实际挂载。以 `weight_transport=local` 进入目标机只读权重流程，以 `nfs` 进入主节点只读共享流程。
3. 用 `GET /backend-deployments/{id}/model-hub/models/{model_id}/manifest` 获取支持该接口的 worker 的本地文件清单。提交清单、完成校验，再登记模型。目标分节点的下载和 SSH 复制共用 `POST /ollama-nodes/{id}/transfers`，失败后调用原任务的 `/retry`。

1. Under **Node Management → SSH Compute Nodes**, select **Reuse target Model Hub (no NFS)**. Start Model Hub on the target, prepare its weights, then start or restart the app backend.
2. With the app service identity, read the node policy from `GET /managed-nodes` and confirm the mount with `GET /backend-deployments/{id}/model-hub`. `weight_transport=local` identifies the target model store, and `nfs` identifies the primary read-only share.
3. For compatible workers, read the local file manifest at `GET /backend-deployments/{id}/model-hub/models/{model_id}/manifest`. Submit and verify it before registering. Target downloads and SSH copies use `POST /ollama-nodes/{id}/transfers`. Resume a failed job using its `/retry` route.

应用内打开「权重管理 → 路径与应用接入」，或查看 [跨节点权重协议](docs/model-weight-transfer.md) 和 [分节点准备 API](docs/remote-ollama.md)。 / Open **Weight Management → Paths and app integration** or consult the [cross-node weights protocol](docs/model-weight-transfer.md) and the [remote preparation API](docs/remote-ollama.md).

## Image Studio 节点权重传输

VOS 应用通过 `GET /managed-nodes` 查询节点的 `app_model_hub_local` 和 `app_model_hub_nfs`，通过 `GET /backend-deployments/{id}/model-hub` 查询可用的 `weight_transport`。删除自己部署的 SSH 后端时默认保留权重，传 `delete_weights=true` 可同时清理该部署的私有权重传输目录。见[部署 API](docs/application-backend-deployment.md)和[传输协议](docs/model-weight-transfer.md)。

VOS applications read `app_model_hub_local` and `app_model_hub_nfs` from `GET /managed-nodes` and the available `weight_transport` from `GET /backend-deployments/{id}/model-hub`. Removing an owned SSH backend retains copies by default. Pass `delete_weights=true` to clean its private transfer directory. See the [deployment API](docs/application-backend-deployment.md) and [transfer protocol](docs/model-weight-transfer.md).


Image Studio 按节点设置使用目标 Model Hub 或主节点 NFS。共享不可用时，可经受信部署通道上传主节点权重。各方式使用清单记录模型协议 ID、权重角色、文件名、大小和 SHA-256。上传每块最多 1 MiB，断开后可从已接收字节数继续。凭据由部署控制面注入，部署的公开配置和列表不返回该凭据。接口见 [API 参考](docs/api-reference.md)。

校验通过后，Image Studio 将该模型登记到部署所在节点。目标 Agent 须在线，实际硬件、模型及运行设置须匹配实测校准，调度器再按目标节点预算安排运行。参考图及生成结果通过同一部署通道传递。部署仍有在途任务时，先等任务结束或取消，再停止或移除部署。

只负责协调远端执行的 Image Studio 主节点可以在本机模型清单为空时接收服务绑定。模型仍按目标节点的校准和资源预算获准运行。
## 模型思考参数

「添加单个模型」与「编辑元数据」允许填写可选的 Chat Completions 思考控制。模型目录返回 `reasoning_control`，包含 `format`、`efforts` 和可选 `default`。例如 `{"format":"openai","efforts":{"off":"none","high":"high"},"default":"high"}`。各模型填写后端实际支持的档位和发送值；留空时可使用上游目录声明。管理 API 在添加上游的 `models[]` 或 `PATCH /api/v1/models` 接收同一结构。显式传 `null` 可清除当前配置。

内置 Ollama 在模型目录中按后端声明公布思考能力，仅支持开关的模型只提供开启和关闭。Responses 无状态推理走原生接口，使用 reasoning.effort，Chat Completions 使用 reasoning_effort。vLLM 和在线 API 按各模型声明的参数与档位接入。

ModelInfer 后端停止或不可达时，其模型从可调用目录和 Auto 候选中移除，恢复并通过探测后重新加入。

## 镜像仓库

Rust 镜像客户端的构建产物由 GitHub Actions 的 Build Image Hub client 工作流生成，覆盖 Linux 和 macOS 的 amd64、arm64。使用当前机器的客户端执行 `image-hub-client --ih-addr <host:port> pull <镜像:标签>` 或 `push <镜像:标签>`。镜像名之后可传入 Docker 参数，例如 `-- --platform linux/arm64`。客户端保留上游镜像名并自动关闭临时转发。

V-Scheduler 内置「镜像仓库」继续提供 `image-hub.sh` 一键命令，由应用下载对应系统和架构的客户端并校验后执行。构建 V-Scheduler 服务镜像时，在构建机设置 `SCHEDULER_IMAGE_HUB_CLIENT_DIR`，指向同一客户端构建产出的四个二进制及对应的 `.sha256` 文件所在目录。运行已安装的应用时，客户端从 VOS 内的页面路径下载。

镜像仓库内可选择上游镜像源、指定目标镜像架构，查看拉取和归档导入的执行状态，并从标签详情复制分发命令。原有仓库和标签详情书签会自动打开对应页面。镜像仓库 API 路径与请求格式保持兼容。

In **Image Registry**, choose an upstream mirror and target architectures, track pull and archive import tasks, and copy distribution commands from tag details. Existing registry and tag detail bookmarks open the corresponding page. The Image Registry API paths and request formats remain compatible.

若节点监控组件在准备镜像时失败，可在「推理部署 → 节点监控 → 节点详情」的组件错误下选择镜像源。V-Scheduler 按目标节点架构拉取镜像，准备完成后自动重新部署监控组件。该流程调用既有镜像仓库拉取和节点监控部署接口。

If a monitoring component cannot prepare its image, open **Inference Deployment → Node Monitoring → Node Details** and choose a mirror beneath the component error. V-Scheduler pulls for the target architecture and automatically redeploys after the image is ready. The workflow uses the existing image pull and node monitoring deployment APIs.

The built-in Image Registry serves the matching Linux or macOS client from the installed VOS app. Existing `image-hub.sh` commands verify the download before running it. For a Scheduler image build, set `SCHEDULER_IMAGE_HUB_CLIENT_DIR` on the build host to the directory containing the four platform binaries and their `.sha256` files from one client build.

在「镜像仓库 → 设置 → 上游认证」一次性保存私有仓库的拉取凭据。Scheduler 自动用于 SSH 节点直拉和主节点转传，新部署和重试时即时生效。部署 SSH 应用后端时，Scheduler 优先复用目标节点匹配架构的已有镜像，再尝试直拉。目标直拉失败时，主节点可以下载目标平台的带标签镜像并通过 SSH 导入。镜像准备期间保持 `pending`。应用仍通过既有 API 提供它的 Profile 镜像。 [部署接口](docs/application-backend-deployment.md)

启动内置推理时，V-Scheduler 检查各节点的 Docker 镜像。对于缺失的镜像，先在「镜像仓库」拉取或导入对应标签，再启动部署。V-Scheduler 会通过节点管理中已登记的连接，将仓库中已有的镜像导入目标 Docker。

控制端访问镜像仓库，目标节点使用已登记的 SSH 或本机连接接收镜像，仓库可保持回环监听。遇到 20730 时检查控制端的镜像仓库，遇到 20729 时在部署进度中检查目标节点连接、Docker 权限及可用磁盘空间。部署 API 路径和请求格式保持不变。

VOS 管理员打开 **V-Scheduler → 镜像仓库**。用「拉取镜像」把上游镜像存入本地仓库，已有镜像可按仓库或标签同步。离线环境可用「导入镜像」上传 Docker 或 OCI 归档，省略目标名称时保留归档中的镜像名。任务面板显示进度和失败原因。仓库的管理数据与镜像层分别保存在应用的 `image-hub/` 和 `image-registry/` 持久化目录。

部署时，在镜像详情复制标签的部署地址。到 **高级管理 → 节点管理 → 应用后端**，选择应用和节点，部署使用应用清单中的匹配镜像。默认数据端口为本机 `127.0.0.1:36113`。跨节点部署时，在 VOS 应用配置里将 `SCHEDULER_IMAGE_HUB_BIND` 改为该节点可达的宿主机内网地址，并按目标 Docker 的要求配置对此 HTTP 仓库的访问。数据端口供受信网络使用。

在「镜像仓库 → 接入指引」填写从来源机器的 `docker image ls` 复制的完整 `仓库域名/路径:标签`。按「上传镜像」和「下载镜像」分别在来源与目标机器执行。标签写错时，上传脚本会列出同仓库的本地标签供核对。回环地址仅指向执行机器，默认请在 VOS 宿主机运行。若有 SSH 登录权限，可在另一台机器先运行 `ssh -o ExitOnForwardFailure=yes -N -L 127.0.0.1:36113:127.0.0.1:36113 user@VOS_HOST`，替换登录目标及实际仓库端口，保持连接，再运行复制的命令。也可按上文配置受信内网地址，重新打开指引后复制命令。跨内网直连需要 socat，本机或 SSH 转发只需本机 Docker。管理 API 契约保持不变。

In **Image Registry → Access Guide**, paste the complete `registry.example.org/path:tag` from `docker image ls` on the source machine. Run **Push Image** on the source and **Pull Image** on the destination. If the tag is missing, the push script lists local tags from the same repository. Run loopback commands on the VOS host. With SSH access, run `ssh -o ExitOnForwardFailure=yes -N -L 127.0.0.1:36113:127.0.0.1:36113 user@VOS_HOST` on the Docker machine, substituting the login target and actual registry port. Keep the connection open and run the copied command in a second terminal. Alternatively, configure a trusted LAN address as described above and reopen the guide. Direct LAN access requires socat. Local access and SSH forwarding use the local Docker daemon directly. The management API contract is unchanged.

删除标签或仓库后，可在「垃圾回收」中先预演，再释放无引用的镜像层。操作范围为 V-Scheduler 的仓库数据。使用中的部署应保留相应标签，方便之后重新拉取。在侧栏打开「API 文档 → 镜像仓库 API」，可查看管理端点、参数和认证方式。请求仍使用 VOS 管理员 Bearer token，API 路径和参数保持原样。

VOS 管理员在「权重管理 → 模型接入状态」可查看权重进度、服务状态和执行位置。内置 Ollama 显示本机 VOS，外部服务显示网关连接的上游主机。若上游使用代理，其后的物理节点无法确认。远程权重标为由上游管理。在「模型与上游」选择模型并点「测试」，发送试聊请求后返回状态页查看实际选中的上游、结果和时间。失败可在试聊中查看可达性、网络、鉴权、模型未加载或超时等原因。同一登录身份在当前浏览器刷新后仍能看到每个模型与上游的最近结果。浏览器清除站点数据或禁用本地存储时，刷新后可能无法恢复。

GET /api/v1/model-lifecycle 需要 VOS 管理员。download 为 null 或包含 phase 和 0–1 的 progress；model_running 为布尔值或 null；upstream_models 中 weight_source 为 upstream 或 unlinked。POST /api/v1/upstreams/probe 返回可选的 diagnosis 和 test_diagnosis，包含 code 和 reachability（reachable、unreachable、unknown）。试聊通过正常 /v1 接口调用。 界面使用既有 GET /api/v1/upstreams 的 id、source 和 base_url，仅从地址显示主机与端口；使用 GET /api/v1/auth/me 的 auth_method 和 identity.sub 隔离当前浏览器中的试聊结果。最多保留 200 个模型与上游的最近状态、时间和主机，试聊内容不写入存储。API 契约无变化。

统一入口、身份与调度责任见[统一接入指南](docs/application-integration.md)，各 profile 的实际发布与验收范围见[验收记录](docs/validation.md)。

「模型与上游」初次打开时所有来源卡片默认折叠。点击标题展开；刷新列表保留手动展开，搜索临时展开匹配的卡片，清除搜索后恢复原状。API 不受影响。

「模型与上游」按计算后端合并同一类的托管上游。「Ollama」包含主节点和分节点的 QA、Embedding、Rerank，「V-Lens OCR」包含应用自带、分节点和托管的 OCR。展开卡片，在模型行的「执行节点」查看节点管理中配置的名称。没有可验证的关联时显示「未确认」。每个模型沿用原有 ID、调用方式及路由设置。

In Models & Upstreams, managed sources of the same backend share a card. Expand **Ollama** for QA, embedding and rerank across nodes or **V-Lens OCR** for bundled, branch and Scheduler-managed OCR. The model row's **Execution node** column shows the configured name from Node Management when the association is known. Model IDs, API endpoints and routing controls are unchanged.

Anthropic 兼容上游可[自动探测并保存鉴权方式](docs/application-integration.md#anthropic-upstream-auth)，也可指定 Bearer 或 `x-api-key`。客户端使用自己的 V-Scheduler Key 或 VOS token，网关按上游设置单独发出上游凭据。

本轮新增：资源页的「推理等待队列」、试聊有界排队和取消、交互/后台优先级与等待老化；模型仓库的「模型接入状态」统一关联权重、推理服务、网关和调度绑定。自带 Ollama 默认保留空闲模型 60 秒，跨 QA、Embedding、Rerank 调用可保留多个模型；空闲时保留已确认内存，调用前恢复完整计算预算，资源不足才按空闲先后确认卸载，到期仍卸载。管理员可设置 0..600 秒，0 保留每次卸载的行为。已验证身份调用自带 Ollama 且开启驻留时，未提供排队头会自动等待最多 30 秒，协调旧客户端并发与模型切换；显式 0、关闭驻留和其他后端仍立即准入或返回 429。使用方式、内外地址和边界见[排队与驻留接入](docs/application-integration.md#inference-queue-residency)。

原仓库的[文件选择下载 API](docs/file-download-api.md)、[网关协议](gateway/docs/api-protocols.md)、[注册与路由](gateway/docs/routing.md)、[鉴权](gateway/docs/auth.md)及其他网关指南已集中到本仓库；各文档标明统一应用入口与历史验证内容。

[HybRAG 后台网关身份](docs/hybrag-gateway-identity.md) 使用同 VOS 可信交接和独立推理凭据；不使用 Scheduler submitter token 代替网关 key，不授予管理权限。新 Voice 输入边界见其接入文档。

V-Voice 已就绪并声明相应接口的模型自动继承应用资源预算，新增模型、应用升级均可沿用同一接入方式。匹配的模型校准可提供更准确的预约；Scheduler 继续检查 CPU、内存、GPU、并发与停止确认。其他托管上游可按上游或应用配置共享预算。现有推理 API 的请求与响应格式保持一致，详见 [Voice 接入](docs/v-voice-auto-binding.md)。

[Music / Desensitize / Image Studio 可信绑定](docs/application-auto-binding.md) 按实测运行设置、模型参数和输入限额接入调度；清单包含 Thor MusicGen-small / SD-Turbo、AMD MusicGen-small，以及 AMD / Thor / L4T Desensitize NER/OCR 的独立实测预算。各模型仅在完整运行设置与输入范围匹配时接入，具体真实业务验收见文档。

Image Studio 的 ARM CPU 主节点会在 SD Turbo 权重就绪后自动注册已校准执行器。当前支持 F16、512×512、最多 4 步、单张输出。查看 Image Studio 的「生成 → 计算节点 → 主节点」，并在 V-Scheduler 的任务详情核对执行节点。现有生成 API 沿用相同请求和响应格式。


校准的 Ollama 模型在 Chat Completions 中接受 `max_tokens` 或 `max_completion_tokens`，两者只能提交一个，共用模型的最大输出预算。未显式提供 `options.num_predict` 时按本次请求的输出限制执行。 For calibrated Ollama chat models, send either `max_tokens` or `max_completion_tokens`. Both use the same approved output budget. If `options.num_predict` is omitted, the request’s output limit is used.

模型预算列表读取应用的网关快照，显示各模型执行器的默认预算；模型 ID 中的组织路径和量化后缀保持完整。Image Studio 的 L4T SD-Turbo 使用实测的 Q4 / 1.5 GiB VRAM / 128×128 VAE 分块 / CPU 文本编码器配置，按 2304 MiB 统一内存预算准入，保留节点的安全预留；其他平台使用各自的校准参数，实际内存不足时继续排队。

[V-Sub 私有 worker 可信绑定](docs/v-sub-auto-binding.md) 使用完整 namespace、worker generation 和已实测原生模型模板；L4T 与 Thor 的最终 Root worker 已通过真实字幕、直调/网关、业务取消和 generation 重启验证。

网关源码位于本仓库 `backend/src/router/`，与调度、模型仓库运行在同一个 Rust 进程；统一镜像使用原飞书 `v-scheduler` 列，构建命令见[源码与构建](docs/unified-application.md#source-ownership)。

V-Scheduler 统一安装包包含 V-Router 网关与调度控制器，提供一个界面和文档入口。模型目录、上游、自动发现、试聊、协议适配、用量和原有模型 API 由 Rust 网关统一提供；任务、许可、节点和资源统计由控制器管理。顶部登录身份使用随主题变化的文字颜色。安装后自动发现支持的应用与模型；界面“应用接入”说明本地、云端及 V-Voice 主动接入方式。API 与端口兼容说明见[统一应用说明](docs/unified-application.md)。 网关接口若返回 HTML 等无效 JSON，界面会提示检查服务与访问路径，不会将错误响应写入模型列表，切换语言仍可使用。

模型管理已使用 Rust/Axum 与 Rust WebAssembly 界面 合并，入口为「权重管理」：本地模型、HF/ModelScope/Ollama 下载、选定权重文件与追加下载、更新、压缩包导入、下载任务、三类 Ollama 与外部推理服务卡片、别名和容器引用均在同一应用内。安装时选择原 Model Hub 共享目录即可接管，保留原模型文件、注册表和任务；三个预热开关默认关闭。Ollama 仍由 `modules/ollama` 构建，打包继续读取原飞书 `ollama_server` 列。

在「权重管理 → 推理服务」中，管理员可为内置对话、向量和重排实例分别设置「自动预热」。开关默认沿用安装设置，修改后会保留。开启时按调度预算预热配置的模型标签，缺少权重时先下载。关闭后不再开始新的预热，当前请求自然结束。预热完成后仍按模型空闲保留策略卸载。需要排查时看卡片的预热状态。 API 支持 GET /api/v1/ollama-preload · PUT /api/v1/ollama-preload。

仓库下载请求携带应用 User-Agent，兼容 ModelScope 权重 CDN；下载失败时，任务提供 HTTP 状态、网络、磁盘空间或校验等安全错误码，保留已有模型与可续传文件。

VOS 更新加密登录记录时，V-Scheduler 通过平台接口核对当前账号。同一账号续期无需刷新页面。推理部署恢复连接后自动重新读取卡片和设置，保留搜索和未保存的编辑。提交失败的写操作请先核对结果再手动重试。退出或切换账号后旧凭据失效。API 和权限要求不变。

When VOS updates encrypted login data, V-Scheduler checks the current account through the platform bridge. Renewal for the same account requires no page reload. Inference Deployment reloads cards and settings on reconnection while keeping filters and unsaved edits. Check the result before retrying failed writes manually. Signing out or switching accounts discards the previous credentials. API contracts and permissions are unchanged.

在「节点管理 → 节点与权限 → VOS 应用发现的节点」可查看与「资源与任务 → 执行资源」一致的宿主机实测数据，包括 CPU 使用率与逻辑处理器数、内存已用／总量／可用、GPU 使用率及采样时间。采样缺失或过期时会显示暂不可用。节点发现记录可以仍然有效。两处沿用调度管理 API 的 GET /nodes，内置推理采样位于 modelinfer_source.node.host_resources。

推理部署在运行时启动或断线时保留全部页签，内容区显示原因并自动重试。也可点「重试连接」，无需刷新整个页面。调度管理 API 中的运行时健康检查沿用原有接口。

顶部「关于」在所有页面均可打开，显示当前 VOS App 版本、运行配置，以及 controller、独立节点后端和 Ollama 共三个容器的镜像名与版本标签。

v0.0.31 修复浏览器 `Origin` / `Accept-Encoding` 透传导致原生推理拒绝或桥接解析失败的问题，已更新 192、229、232 并开展七个兼容应用的真实调用回归；逐 profile 结果和环境限制见[客户端验收记录](docs/validation.md#v0031-installed-client-compatibility)。

v0.0.30 将 Router 与模型仓库合入 Scheduler 的同一 Rust 进程，安装共四个容器；原网关/模型仓库别名、九组端口和共享目录保持兼容。192、229、232 的安装、取消恢复、重启恢复与五分钟稳定性结果见[验证记录](docs/validation.md#v0030-publication-and-installed-acceptance)。192 的 BGE-m3 / 重排序仍可能因现有容量和观测内存余量被拒绝，该环境限制未被绕过。

自带 Ollama 调用中断后，控制器自动向固定后端核验原生加载与进程退出状态；停止已确认就释放残留许可并恢复后续调用。活动调用、停止未确认及其他应用的预约不会被清除。待核验的旧调用占用资源时，接口会明确提示停止核验，而非笼统地提示机器忙。

网关向推理后端转发时移除浏览器 `Origin` 和 `Accept-Encoding`，避免 Ollama 将来自 VOS / V-ChatCut 的服务器调用误判为跨域请求，并确保协议转换可以解析 JSON / SSE。

本地同步推理在资源忙时及时返回 HTTP 429，自动绑定尚未就绪时返回 HTTP 503；网关不再静默等待数分钟而使客户端超时。

试聊沿用现有页面。Router 直接连接自带的三个后端，上游名为 `v-scheduler/ollama-qa`、`v-scheduler/ollama-embedding`、`v-scheduler/ollama-rerank`，不通过 Model Hub 发现。模型管理与调度任务使用独立 API 命名空间。内部别名、外部宿主端口、完整 API 与接管说明见[模型管理接入](docs/model-management.md)及应用内「模型管理 API」。

试聊在等待响应、模型思考和接收正文时显示当前阶段与耗时；请求期间发送按钮变为「停止」，可取消本次调用并保留已收到的正文；停止后由后端核验计算退出再释放资源。思考流与正文分别识别，只有正文作为回答。HTTP 成功后的流错误和没有正文的结束会明确报错，避免空白或一直显示省略号。

自带 Ollama 的完整 SSE `[DONE]` 事件作为同步计算结束证据；客户端在该事件后关闭连接，不再因尚未读取传输 EOF 而留下停止未知的许可。此规则只用于固定来源的自带 Ollama；中途断连、残缺事件及其他后端仍保留原停止确认要求。

「节点管理 → 分节点后端」用「部署分节点后端」一步启动并接入独立后端。目标只需 SSH 和 Docker，使用专用端口及权重卷。同一部署已运行时直接复用，目标上的 VOS 主服务独立运行。点击节点标签展开后可看到镜像准备、传输、启动和模型权重任务的状态。部署接口的 GET 回执包含进行中的 `deployment_progress`。部署和旧版接入兼容见[分节点后端接入说明](docs/remote-ollama.md)。

## Host alias、内部端口与宿主机端口

以下是所有 profile 共用的默认映射。`<vos-host>` 为安装该应用的 VOS 宿主机 IP 或域名；192、229、232 三台测试机分别使用 `192.168.1.192`、`192.168.1.229`、`192.168.1.232`。内部地址仅在 Docker `vos_default` 网络解析，完整 URL 在地址前加 `http://`。安装时修改端口参数后，以实际安装值为准；应用内「API 文档 → 模型管理 API」显示配置后的地址。

| 功能 | 正式 Docker host alias:内部端口（兼容名另注） | 宿主机 host:外部端口 | 主要路径与用途 |
|---|---|---|---|
| 统一推理、网关管理及统一界面 | `v-scheduler:8080`；兼容：`v-scheduler-gateway:8080`、`v-router:8080`、`v-router-backend:8080` | `<vos-host>:22888` | `/v1/*` 推理；`/api/v1/*` 网关管理；`/` 界面 |
| 调度接管与资源管理 | `v-scheduler:38120`；兼容：`v-scheduler-backend:38120`、`v-scheduler-frontend:38120` | `<vos-host>:38120` | `/api/v1/*` 任务、许可、节点、执行器及统计 |
| 模型仓库管理 | `v-scheduler-node-backend:6005`；兼容：`v-scheduler:6005`、`v-scheduler-model-hub:6005`、`v-scheduler-model-hub-backend:6005` | `<vos-host>:36005` | `/api/v1/*` 模型、选中文件下载、更新、导入、别名、引用和后端管理；`/openapi.json` |
| Ollama QA 原生管理 | `v-scheduler-ollama:11434` | `<vos-host>:12434` | `/api/*` 模型清单、拉取、详情、加载/卸载及原生推理 |
| Ollama QA 推理网关 | `v-scheduler-ollama:11535` | `<vos-host>:12535` | `/v1/chat/completions` 聊天；`/metrics` 指标 |
| Ollama Embedding 原生管理 | `v-scheduler-ollama:11435` | `<vos-host>:12435` | `/api/*` 原生模型管理及向量推理 |
| Ollama Embedding 推理网关 | `v-scheduler-ollama:11536` | `<vos-host>:12536` | `/v1/embeddings` 向量；`/metrics` 指标 |
| Ollama Rerank 原生管理 | `v-scheduler-ollama:11436` | `<vos-host>:12436` | `/api/*` 原生模型管理及重排推理 |
| Ollama Rerank 推理网关 | `v-scheduler-ollama:11537` | `<vos-host>:12537` | `/v1/rerank` 重排；`/metrics` 指标 |

旧角色别名继续接受原生端口 11434 和推理端口 11535，由节点后端按 HTTP Host 转发到各自角色。新接入使用上表的分角色端口。

可配置的外部端口参数：

- `V_ROUTER_HOST_PORT`：默认 `22888`。
- `SCHEDULER_HOST_PORT`：默认 `38120`。
- `MODEL_HUB_BACKEND_HOST_PORT`：默认 `36005`。
- `OLLAMA_QA_HOST_PORT`：默认 `12434`。
- `OLLAMA_QA_GATEWAY_HOST_PORT`：默认 `12535`。
- `OLLAMA_EMBEDDING_HOST_PORT`：默认 `12435`。
- `OLLAMA_EMBEDDING_GATEWAY_HOST_PORT`：默认 `12536`。
- `OLLAMA_RERANK_HOST_PORT`：默认 `12436`。
- `OLLAMA_RERANK_GATEWAY_HOST_PORT`：默认 `12537`。

应用内「API 文档 → 应用接入 / 模型管理 API」与[统一接入指南](docs/application-integration.md)分别注明统一正式别名和旧客户端兼容别名，端口表不只列旧 Router 的兼容入口。

新应用和已有应用后续适配统一推荐使用 `v-scheduler`，按功能选择 `8080`（网关）、`38120`（调度）、`6005`（模型管理）。统一容器只有这一个正式 host alias，其余七个名称全部作为兼容别名保留；与旧独立 V-Router 共存时，共享的 `v-router` 兼容别名可能解析到旧容器，不应用于传递 V-Scheduler 私有凭据。

同一行的兼容别名指向同一个容器和端口，不产生额外服务或宿主机映射。`host.docker.internal` 是网关容器中的 Docker 宿主机别名（`host-gateway`），用于访问宿主机已发布端口，例如 `host.docker.internal:38120`；它不是新增服务，也没有单独的固定端口。

网关还在同一 `22888` 端口提供 `/scheduler/api/v1/*` 调度代理和 `/model-hub/api/v1/*` 模型管理代理。VOS 内统一入口为 `/app/com.ictrek.v-scheduler/`；模型管理前缀为 `/app/com.ictrek.v-scheduler/model-hub/api/v1/*`，网关 API 前缀为 `/api/com.ictrek.v-scheduler`。聊天、向量、重排的推理和指标端口依次为 `11535`、`11536`、`11537`；跨后端统一模型名和调度入口使用 `v-scheduler:8080/v1/*` 或 `<vos-host>:22888/v1/*`。

这些别名由 V-Scheduler 自己声明；原 Model Hub 的别名、端口及共享目录保持原应用所有权。共享模型目录仍在安装时选择，沿用原 Model Hub 所选公共目录即可。

0.0.20 起，“节点管理”通过 VOS App 发现和管理节点：读取 ModelInfer 已有节点及监控、保存预算规划、管理已受控接入节点的预算与执行器、撤销服务凭据并查看操作记录。用户无需逐台部署 Agent。ModelInfer 远端调度控制接口已预留，验证前保持不可调度；底层固定多节点在线许可协议已通过隔离验收，不等于真实多机部署已经接入。见[节点管理](docs/node-management.md)。

ModelInfer 和 Image Hub 的 Rust 后端、管理页面及构建定义位于 [推理管理源码](backend/platform/README.md)。这一源码导入不改变当前 VOS 安装行为。

在「节点管理 → SSH 算力节点」中，管理员可以保存密钥或密码连接、自动识别或指定 Profile，并验证节点拉取镜像和启动容器。登录 VOS 的用户和持有服务凭据的应用可查看脱敏清单。见 [SSH 算力节点](docs/node-management.md#ssh-算力节点--ssh-compute-nodes)。
重新扫描会在硬件探测成功后刷新识别结果。SSH 临时中断时，节点保留上一次成功识别的 Profile，可以稍后重试。

管理员可在「节点管理 → 迁移 ModelInfer 部署」预览并导入已有部署。VOS 确认旧 ModelInfer 未安装或已卸载后自动启动内置运行时。 更新后的 ModelInfer 支持本机免密节点、部署级脚本覆盖和节点电源操作，见[推理部署操作与 API](docs/inference-migration.md#modelinfer-本机节点部署文件和电源--local-nodes-deployment-files-and-power)。如需保留旧部署，请先停用旧应用并导入，再从左侧导航打开「推理部署」。列表和详情在同一工作区操作。SSH 算力节点在「节点管理」登记。存储集群由独立的 VOS 集群管理应用维护。对应端点可在「API 文档 → 调度管理 API」查看。现有推理运行时及迁移接口契约保持一致。文件备份、运行时启用和集群配置见 [迁移与集群节点指南](docs/inference-migration.md)。

「推理部署 → 推理镜像」每次打开或刷新都会读取飞书发布表的 `infer_images`。表格由人工维护：第一行从 B 列开始填写仓库名，A 列填写 `YYYYMMDD`，行序不限。每列独立取有有效标签的最新日期，保留该日期的每个不同标签，并拼为 `repository:tag`。同名仓库列可分别跟踪不同模型。管理员选定节点可查看准备进度、继续拉取、重新拉取或删除。新安装默认启用「ModelInfer 本机免密访问」，「ModelInfer 宿主机 PID 模式」默认为 `host`。控制器以特权模式运行。升级时请核对旧配置。管理员在「推理部署 → 推理镜像」选择「主节点（本机）」即可拉取。无需本机访问时关闭该选项并清空 PID 模式。API 路径和鉴权不变。安装已有卡片的镜像配置继续使用其固定引用。详见[推理镜像操作和 API](docs/inference-migration.md#推理镜像目录)。

「资源与任务 → 执行资源」也可查看仅观察节点的实际 CPU、内存和 GPU 使用情况。参见[节点资源采样](docs/inference-migration.md#查看节点实际资源--view-live-node-resources)。

接管已有部署、打开应用内推理和集群管理，以及配置跨主机管理凭据，见 [推理接管与集群节点](docs/inference-migration.md)。

0.0.21 修复同日升级可能沿用旧控制器镜像的问题：所有运行配置均强制检查并拉取当前发布镜像，避免安装版本已更新而后台代码仍停留在旧版。

同步模型后端现在可通过 `POST /api/v1/permits/{id}/verify` 核验并原子认领
V-Router 的同一次预算。配置独立的 `permit_executors` 权限，后端不需要、也不能
复用网关令牌或再预约一份资源。普通与 delegated 子许可均绑定执行令牌、模型、
地址和执行器；参见[应用接入指南](docs/application-integration.md)及
[完整契约](docs/integration-standard.md)。

VOS 安装中的 V-Voice 可由现有发现器主动接入：控制器核验同一 VOS 的应用身份，
仅为匹配已校准硬件与运行设置、且模型文件已就绪的模型建立受限服务身份和执行器，
自动推送持久化的绑定版本。网关与内置 Agent 热更新配置，无需用户分发令牌。
未校准模型继续拒绝，资源不足继续排队或拒绝；见 [V-Voice 主动接入](docs/v-voice-auto-binding.md)。
V-Voice 已验证的 Python 直调若在准入回执返回前超时，协调器会在租约过期后原子回收从未认领的许可，避免一次失败永久占用预算。只处理匹配当前可信 `0.0.21` / `0.0.22` 绑定的直调；已认领、关联任务、委派和未知计算仍保留预约，详见上述主动接入文档。
V-Voice 0.0.26 及以前的原生音乐单独匹配已实测的 `execution_settings.music` 和逐模型时长/提示词边界，不能继承语音审批；没有真实生成及停止证据时保持不可调度。

面向 VOS 应用、其他服务、脚本和第三方 worker 的独立资源调度应用。统一管理耗时任务的排队、资源预约、执行许可、取消与故障恢复。

**运行组件包括 Rust controller、节点后台服务、Rust WebAssembly 管理界面和 V-Router 兼容接口。正式安装包见 [GitHub Releases](https://github.com/ictrektech/V-Scheduler/releases)。完整设计的后续能力不代表当前已支持。**

- 应用名称：V-Scheduler；中文显示名：资源调度。
- VOS app ID：`com.ictrek.v-scheduler`。
- 仓库：`git@github.com:ictrektech/V-Scheduler.git`。
- VAI 子模块路径：`apps/V-Scheduler`。

## 统一配置与接口契约

网关、调度器与模型仓库共用配置/身份说明和[错误契约](docs/api-contract.md)。VOS 根地址可通过 `SCHEDULER_VOS_URL` 提供给统一 Rust 服务，原 userinfo 覆盖保留。统一模型仓库入口复用网关登录；原生受信任内网接口保持兼容。应用 API 错误统一提供 `code`、`request_id` 与 `X-Request-ID`，保留旧 `error.message` / `detail`；前端统一服务路径、令牌轮换和错误解析。成功响应及推理协议保持原样，具体调度拒绝原因不会再被折叠为没有业务码的通用错误。模型下载的终态发布与活动记录清理保持同步，失败后可立即重试。

## 设计与接入标准

**[统一接入指南](docs/application-integration.md)**：模型仓库推理服务卡片、模型网关注册、调度接管与停止确认按同一实例的生命周期衔接；vLLM 主动注册、public/private、是否启用调度、共享模型目录及远端节点也统一在这一份文档维护操作步骤。应用内「API 文档 → 应用接入」也指向该指南。

应用内「模型与网关 API」同时列出正式的 `v-scheduler:8080/v1` 和兼容的 `v-scheduler-gateway:8080/v1`、`v-router:8080/v1`、`v-router-backend:8080/v1`；「调度管理 API」列出控制器直连和新旧网关代理地址。多个 host alias 是统一容器按原服务角色保留的 DNS 名称，不会增加容器；端口区分网关、调度和模型管理入口。

连续调用遇到 `WAIT_STOP_CONFIRMATION` 时，统一网关最多等待八秒重新申请准入，仅在原生停止确认后转发一次推理；其他容量拒绝仍立即返回。`WAIT_MEMORY_HEADROOM` 单独表示可用宿主内存不足，内置本机执行组件在申请许可时重新读取可用 RAM，避免使用卸载前的旧采样。系统安全余量、远端节点验证及未知停止预约保持有效，见[接口与错误契约](docs/api-contract.md#本机内存余量与连续调用)。192 的受限语音/CPU 脱敏配置和 232 的 V-Sub CPU 执行使用匹配硬件、运行参数及最大输入的校准，不能据此批准其他模型或 CUDA 插件。

已加载的内置 Ollama 模型空闲时保留固定原生后端 `/api/ps` 刚确认的内存预约，并核验原生计算槽位空闲；复用前原子恢复完整计算预算，只从剩余内存需求中抵扣已确认驻留部分；尚未分配的运行预算、其他预约和系统安全余量仍须满足。统一内存只抵扣一次，独立显存与宿主 RAM 分开核算；无法确认驻留占用时不抵扣。模型“直接放行”按完整模型 ID 匹配，支持上游 ID 和原生模型名包含 `/`。编辑上游时 API Key 留空仍保留原值，“测试”由服务端使用已保存的密钥，不向页面回显；更改地址或协议后需重新输入密钥才能测试。


- [详细设计](docs/design.md)：任务协议、资源预约、公平排队、故障恢复、分阶段实施。
- [主副节点传统 CV 任务调度与状态感知](docs/cv-task-scheduling.md)：逐路视频的执行归属与健康判定、对外状态接入协议、节点并发通道、动态选址与离线分片，以及全量 CV 应用接入矩阵。
- [网关资源准入](docs/resource-scheduling.md)：统一应用内的逐模型授权、许可交接与停止证据。
- [公开 API 与接入标准](docs/integration-standard.md)：VOS/非 VOS 客户端、服务身份、提交与 worker 接入、兼容性验收。
- [OpenAPI v1](api/openapi-v1.json)：对应当前 MVP 路由的机器可读 HTTP 接口。
- [现有架构证据](docs/architecture-evidence.md)：只读核验的 VOS 能力及限制。
- [VOS 节点管理](docs/node-management.md)：应用发现、已有监控、预算规划与预留控制接口。
- [节点发现与资源管理](docs/node-resources.md)：只读同步 VOS 节点与监控、Agent 真实 GPU 数据、观察与调度权限的边界及配置。
- [参考设计吸收与分阶段实施](docs/design.md#131-参考设计的增量吸收2026-10-14)：飞书调度/状态感知材料的取舍与验收顺序。

## 维护与部署范围

Scheduler、UI、Agent、协议及打包均由本仓库维护。VOS 平台和 vos-cluster-manager 代码不需要修改。

VOS 上只需安装本应用，本机资源采集作为应用内部组件自动初始化并随控制器运行；不需要用户部署项目、运行 Agent 或填写采集凭据。外部计算节点通过所属 VOS 应用管理，用户不需要另外下载或运行 Agent；未经验证的远端控制保持禁用。

应用保留原业务入口，按任务类型选择接入：只提交任务，或注册 worker 提供执行能力。普通请求无需经过调度器；未接入重任务需要固定预算/设备隔离，否则不能保证整机资源不被抢占。

V-Router 不是所有本地算力应用的必经层。自有异步执行器由原应用直接提交 V-Scheduler 任务；通过 V-Router 的本地同步/流式模型由 V-Router 申请短期 permit；已持有任务预约的执行端若再调用 V-Router，须核验父任务与关联许可，避免重复扣预算。云端上游不占本机 GPU。按真实计算入口确定唯一预约责任，详见[设计中的路径判定](docs/design.md#23-v-router-不是所有算力应用的必经层)。

已纳管的其他节点与本 VOS 节点按各自的资源池预约；外部云端模型不申请本地许可。上游位于其他机器并不自动等于云端，接入步骤见[应用接入指南](docs/application-integration.md)和[公开 API 与接入标准](docs/integration-standard.md)。

界面变更且后端构建输入保持原样时，可在匹配架构的构建机上运行 `./build_image.sh --sheet <Sheet> --application-only <已发布镜像> --frontend-only`。先拉取同架构的已发布镜像。该命令从当前源码重建 V-Scheduler、推理部署和镜像仓库的前端，并沿用基础镜像中的后端与配置。

For a UI-only change, pull the matching architecture’s published image on the build host and run `./build_image.sh --sheet <Sheet> --application-only <published-image> --frontend-only`. This rebuilds the V-Scheduler, Inference Deployments, and Image Registry frontends from source while retaining the base image’s backend and configuration.

发版仍由 `update_version.sh` 创建触发标签。GitHub Actions 调用 Rust 打包工具管理应用商店 SSH 连接、从已发布目录解析依赖、生成拉取包和验证上传回执。应用商店重发可以使用工作流的现有版本参数，重用对应的 GitHub Release 拉取包。

`update_version.sh` creates the release trigger tag. GitHub Actions uses the Rust package tooling to manage the App Store SSH connection, resolve published dependencies, build the pull package, and validate the upload receipt. Use the workflow's existing version input to republish a pull package from GitHub Releases.

## 运行实现（应用开发与维护）

核心服务为 Rust Axum/Tokio + SQLx PostgreSQL，管理界面由 Rust 编译为 WebAssembly，由浏览器加载静态资源。数据库推荐复用独立 PGV 服务，为 V-Scheduler 创建专用 `v_scheduler` 数据库与普通 owner 角色；不连接 VOS 平台内部数据库，不使用 PGV 超级用户或其他应用角色。只需 controller 连接数据库，Agent 无需本地 PGV。测试使用隔离 PostgreSQL 容器。

```sh
export CARGO_TARGET_DIR="$HOME/dev/build/V-Scheduler/target"
cd backend
cargo build --locked
cd ..
cargo build --manifest-path frontend/rust/Cargo.toml --locked --release \
  --target wasm32-unknown-unknown --lib
cargo run --manifest-path frontend/rust/Cargo.toml --locked --release --bin scheduler-site -- \
  "$PWD" "$CARGO_TARGET_DIR/wasm32-unknown-unknown/release/scheduler_ui.wasm" \
  "$HOME/dev/build/V-Scheduler/ui"
# 先将 config/*.example.json 复制到受保护文件，替换身份令牌/地址/预算。
# SCHEDULER_DATABASE_URL 通过受保护环境文件注入，不写入仓库。
"$CARGO_TARGET_DIR/debug/v-scheduler" controller --config /secure/controller.json --ui-dir "$HOME/dev/build/V-Scheduler/ui"
"$CARGO_TARGET_DIR/debug/v-scheduler" agent --config /secure/agent.json
```

在已同步的 Linux 构建机上，以相同的 WebAssembly 产物运行浏览器接口回归。默认使用 `google-chrome`，也可通过 `SCHEDULER_TEST_CHROMIUM` 指定 Chromium 可执行文件。测试覆盖 VOS 会话恢复、API 契约和网关协议。

Run the browser contract tests on the synchronized Linux build host with the same WebAssembly artifact. The runner uses `google-chrome` by default and accepts a Chromium executable via `SCHEDULER_TEST_CHROMIUM`. Tests cover VOS session renewal, API contracts, and gateway protocols.

```sh
cargo run --manifest-path frontend/rust/Cargo.toml --locked --bin scheduler-browser-test -- \
  "$PWD" "$CARGO_TARGET_DIR/wasm32-unknown-unknown/release/scheduler_ui.wasm" \
  "$HOME/dev/build/V-Scheduler/browser-test"
```

服务默认监听 `127.0.0.1:38120`；公开 API 位于 `/api/v1`，公开发现 `/api/v1/discovery`，机器规范 `/api/v1/openapi.json`。VOS 内界面复用当前平台登录，由后端通过 `/v1000/user/check` 校验启用的 `system_admin` 身份；不要求用户填写 Scheduler 令牌。独立部署仍支持服务令牌。节点任务排布显示执行、等待顺序、近期结束任务，并提供取消、受控重试和删除；资源面板显示 CPU、内存与 GPU 占用环图、可展开的逐逻辑处理器占用及一分钟采样曲线。Jetson 统一内存只按系统内存计一次；Orin 的 GPU 使用率在 `nvidia-smi` 不提供数值时读取可用的内核负载计数。连接前可打开清楚标注的演示模式，演示操作只修改页面样例。默认跟随 VOS 语言，支持简中/英文/繁中，手动选择保存于应用自己的存储。

数据库迁移只作用于专用数据库。原有节点/执行器/凭据由 controller 配置保留，动态接入由管理员在界面或管理 API 批准并持久化到专用数据库；第一版每节点一条执行通道、FIFO 排队，资源预约和 V-Router 本地在线许可共享预算。云端请求不申请本地许可。VOS 节点发现/应用清单见节点资源文档。

controller 中每个 executor 的 `resources` 是单次执行的承诺成本；节点可选 `resident_baseline`（CPU millicores、RAM/GPU MiB、GPU 槽位）预留已实测的常驻开销，默认全零。运行时预算先扣常驻基线，再计算未释放的任务预约和在线许可。只有经目标机器实测批准的数值才能写入生产配置。Agent 的执行器配置可选 `health_url`（完整、由运维批准的 URL）；探测失败时暂停该执行器的新任务，旧 Agent 或未配置探测的执行器仍按心跳与资源判断。`/nodes` 分别显示 Agent 心跳、执行器探测、VOS 遥测采样时间；`/tasks` 与任务详情返回明确的 `wait_reasons`，包括离线、排空、执行器异常、承诺容量已满及观测压力。失联时现有 suspect 预约不会自动释放。

失败自动重试只针对已确认停止、可重试错误、声明幂等的执行器；`max_attempts` 为总尝试上限（1–10），退避 3/6/12/24/48 秒。人工重试也受上限约束。失联先进入 recovering/suspect，停止核验前不释放。人工删除只软删除已停止终态记录，保留审计、幂等占位与业务输出。

状态上报兼容只提供起止状态的执行器；可选的 `progress.percent` 使用 0–1 小数，`stage`/`message` 用于展示当前阶段与说明。`/events` 保存每个提交状态版本的进度快照，旧事件的进度为 `{}`；调度器仍以状态和 attempt/fence 为准，不能用进度判断是否已完成。

当前支持经管理员批准的动态 worker/执行器登记，以及固定模板的多节点在线许可。仍不支持 HA、跨节点数据复制、多 GPU 设备级分配、异步多节点 gang 调度或任意远程命令。已验证的目标机器及业务范围见验证记录；Cluster Manager 节点清单接入仍需单独配置和验证。镜像及安装包发布另按仓库既有流程执行。

在已同步源码的 Linux 构建机上运行 Rust 故障注入验收 `cargo test --manifest-path backend/Cargo.toml --locked --test queue_protocol -- queue_protocol_acceptance --exact --ignored --nocapture`。用 `SCHEDULER_TEST_RUNTIME` 指定本地 Scheduler 执行环境镜像。容器使用独立网络、PostgreSQL 和数据目录，覆盖队列阻塞、执行租约、父子许可、代理后端核验以及 VOS 观测失联。

需要验证实际 CUDA 消费者时，使用同一测试目标的 `image_app::image_consumer_queue_acceptance`。设置 `SCHEDULER_TEST_IMAGE_APP` 读取已安装测试容器的镜像和只读 Model Hub 权重挂载，或显式设置 `SCHEDULER_TEST_IMAGE_RUNTIME` 与 `SCHEDULER_TEST_IMAGE_MODEL_DIR`。使用 `SCHEDULER_TEST_GPU_DEVICE` 选择空闲设备，默认索引为 `0`。验收通过独立应用实例检查真实 PNG、网关委派、排空、取消和 Agent 重启恢复。

在「推理部署 → 节点监控」测试 SSH 连接。上传脚本时，同一连接依次完成权限检查、暂存、安装和清理。日志流取消或转发结束后，节点管理服务会释放专用会话。节点断连后，请先重新测试连接，再重试失败的操作。API 路径、权限和参数不变。

节点 SSH 权限矩阵在已同步源码的 Linux 构建机上运行 `cargo test --manifest-path backend/platform/components/modelinfer/backend/Cargo.toml --locked --test ssh_sudo -- root_and_sudo_ssh_matrix --exact --ignored`。测试启动只绑定本机随机端口的 SSH 容器，使用临时密钥和测试账户。可用 `MODELINFER_TEST_SSH_IMAGE` 指定已从测试 Dockerfile 构建的本地镜像。

镜像构建、版本脚本和 VOS 包流程见 [打包与发布](ictrek.app/README.md)。

已完成的检查及部署边界见 [MVP 验证记录](docs/validation.md)。

首次安装不要求已有 `database.env`：PGV 与 Scheduler 均读取当前 VOS 主机注入的 `VOS_POSTGRES_PASSWORD`，VOS 管理员打开 Scheduler 时自动创建其专用数据库和随机普通角色，再启动控制器。VOS 应用详情会遮蔽密码，因此不从该接口读取凭据。旧版 PGV 若使用不同密码，可由安装人员在 VOS 主机运行 `sudo v-scheduler prepare-pgv`，从运行中的 PGV 向 Scheduler 专属 App Storage 写入一次性交接文件；成功后自动删除。PGV 未安装或不可达时保留初始化状态，不回退到 VOS 平台数据库。业务应用和 Agent 使用独立服务身份。

首次配置中断后会继续使用已记录的专用账号。PGV 或 VOS 暂时不可达、PGV 尚未启用或已有初始化正在执行时，只要管理员页面保持打开就会自动重试，间隔逐步增加，最长约 30 秒。错误会显示具体原因与请求 ID。凭据、权限和维护数据库配置错误修正后，点「重试连接」。

如果 PGV 中已有旧数据库而应用存储里的连接配置丢失，先恢复原 V-Scheduler 应用存储。没有备份时，确认旧 V-Scheduler 实例已经停用，再点「恢复旧数据库连接」。只允许接入确认由专用、非特权账号拥有且没有旧实例连接的数据库。服务为当前实例配置独立登录，保留旧库、旧所有者与其密码。只存在于旧本地配置文件的设置仍需从备份恢复。正常重启会复用原数据库。

VOS 同域 API 为 `/api/com.ictrek.v-scheduler/scheduler/api/v1/setup`。`GET` 读取就绪状态。VOS 管理员带 Bearer 用 `POST` 提交 `{}` 继续初始化。确认旧实例停用且收到 `PGV_EXISTING_DATABASE` 后，可提交 `{"recover_existing":true}` 请求恢复。诊断和状态码见「API 文档」中的数据库初始化接口。

VOS 侧导航只有一个 `v-scheduler` 页面；资源任务和 API 文档使用应用内部导航。

VOS 登录接入清单必须声明 `oauth2.client: {}`，与 V-Router 相同；该声明使平台注册客户端并提供已有登录桥接接口。界面不提供单独的令牌登录表单。

Agent 允许空执行器配置：这种模式只上报节点资源，不认领任务，适合先纳管节点、再逐步接入业务。VOS 页面入口带安装版本查询参数，使升级后的 iframe 使用新页面。

Agent 是本应用在节点上运行的资源采集与任务执行后台进程，不是用户需要选择或命名的应用。资源页优先显示 VOS 集群登记名称；未接集群清单时使用该节点 VOS 的 `device_name`，再退回 VOS 上报的主机名。Agent 的 `node_id` 只用于内部协议关联，不作为节点显示名称。每台 VOS 设备安装本应用后自动接入本机采集，内部身份和恢复日志保存在应用私有数据中。

### 网关完整准入与系统资源保护

新版 V-Router 的 VOS 包强制依赖 Scheduler `>=0.0.11`，逐模型批准输入、资源参数与目标 executor。HTTP/SSE、WebSocket 与异步创建均有准入；异步接力和已运行任务子调用必须经数据库核验，不能凭 delegated 声明跳过。`GET /api/v1/permits` 显示模型许可历史，executor `upstream_urls` 绑定实际计算地址。接口以 [OpenAPI](api/openapi-v1.json) 和 [接入标准](docs/integration-standard.md) 为准。

节点 `resident_baseline` 计常驻模型，`safety_reserve` 保护 VOS 余量；默认保留至少 2 GiB/10% RAM、一个 CPU 核和 256 MiB/5% 独立显存，CPU 95% 暂停准入。全部未释放预约与观测余量共同校验，统一内存仅用一个池。未知停止继续占用；关联子许可未停止时父任务不释放、不重试。VOS 安装包从 0.0.109 起取消 controller 的容器内存上限。模板须按真实模型峰值校准，外部未纳管进程及不守契约的模型服务仍需执行端硬约束。

### 本机采集与 Jetson Thor

安装包按 VOS 硬件能力提供 NVIDIA、CPU、Jetson/L4T 与 Thor/Spark 运行配置，GPU 配置自动声明 NVIDIA runtime。首次启动从宿主机 `/proc/stat`、`/proc/meminfo` 初始化本机节点并启动内部采集；空配置也会出现实际资源，重启保留身份与 journal。没有单独部署采集组件的用户步骤。

每个逻辑处理器分别计算两次实际计数器的差值，点击数量可展开逐核心占用。GPU 类型未知显示未知，不默认当作独立显存。Thor 的 integrated 属性独立于 CUDA 上下文和显存查询；统一内存只按系统 RAM 池预算，NVML 不提供的显存数值仍保留为空，不伪造独立显存池。

控制器启动只读取 CPU/RAM，GPU 探测由后台采集完成；重启保留已批准容量，首次安装的 GPU 容量在首次有效心跳后补齐。`nvidia-smi` 超时后必须杀死并等待回收旧进程，旧进程尚未停止时不启动下一次探测，避免驱动阻塞造成探测进程堆积、容器 OOM 和页面失联。采样停滞时保留旧采样时间并拒绝新计算，不把未知资源当作空闲。

管理页的“负载与可靠性”展示最近 24 小时的首次排队等待、任务执行占用、任务失败率和模型许可占用；“模型调用许可”可筛选、分页查看在线模型的节点、预算、停止或移交依据。统计每 30 秒更新，许可历史每 2.5 秒刷新。

`GET /api/v1/statistics` 按服务 `app_id` 隔离，管理员可查看全部。首次等待只取任务第一次分配；执行占用包含分配与停止核验，重试按各次执行统计。失败率为失败 /（成功 + 失败），取消不计入；许可释放不能代表业务推理成功。没有样本时返回 `null`，P95 至少需要 20 条有效样本。新许可保存首次 `released_at`；旧许可没有实际释放时间时保持未知，不使用租约截止时间推算。`GET /api/v1/permits?state=active|suspect|released&cursor=0&limit=50` 提供按状态分页历史。此统计不自动调整节点选择。

数据库仅使用 PostgreSQL 内置表、事务、JSONB、行锁和聚合功能，不依赖 pgvector、pg_search 或 ParadeDB 扩展。

统计回归在已同步源码的 Linux 构建机上运行。设置 `SCHEDULER_TEST_RUNTIME` 为已载入的应用运行镜像，从 `backend/` 执行 `cargo test --locked --test statistics_acceptance statistics_history_acceptance -- --exact --ignored`。测试使用临时 PostgreSQL 和独立网络，默认从仓库的旧数据库迁移建立历史数据。可以用 `SCHEDULER_LEGACY_IMAGE` 指定迁移前的已载入镜像，也可以用 `SCHEDULER_TEST_BINARY` 指定待验收二进制。设置 `SCHEDULER_UI_DIR` 和 `KEEP_TEST_SERVICES=1` 可保留页面验收环境，检查结束后向输出目录 `services.json` 中记录的测试进程发送 SIGTERM 清理。

### 任务跟踪与排查

升级后若旧任务引用的执行器未配置，Agent 会继续上报节点资源并保留该任务的恢复记录。恢复原执行器配置后，Agent 会重新检查该任务。资源预留在执行端确认停止后释放。此行为沿用现有心跳和任务 API，路由与字段不变。

If an older task references an executor missing from the configuration after an upgrade, the Agent keeps reporting node resources and retains the task's recovery journal. Restore the executor configuration to let the Agent reconcile the task. The reservation is released after the executor confirms it has stopped. The heartbeat and task API routes and fields are unchanged.

点击任务的业务 ID 打开详情，概览、状态时间线和执行历史每 2.5 秒持续更新，切换页签保留位置。时间线展示数据库中已保存的状态版本、时间和进度快照，可加载更早事件；执行历史区分每次分配、确认停止及资源占用时长。失败任务显示当前是否允许重试，重试仍保留在原任务历史中。排队详情列出完整等待原因及检查建议，不把已等待时长当作开始时间预测。

任务列表支持状态、应用、节点组合筛选，并搜索业务任务 ID、调度任务 ID、应用和执行器。默认加载最近 200 条；存在更早任务时明确标记筛选范围，并提供“加载更早任务”。打开的详情独立查询原任务，不随列表翻页消失。

`GET /api/v1/tasks/{id}/events?cursor=0&limit=50` 返回单个可见任务的事件，按最新在前排列。`next_cursor` 用于查询更早事件，无更早页时为 null。原 `/events` 的正向增量读取契约不变。

内置三个 Ollama 后端和已下载模型由应用自动纳管，可直接使用现有试聊，无需逐模型批准、SSH 或手写策略。统一调用保留 Ollama 的安装配置和请求参数，采用基于模型大小的保守内存估算，默认独占本机已配置的计算预算；资源忙时等待计算资源。详见 [模型管理接入](docs/model-management.md#built-in-ollama-automatic-scheduling)。

“模型”页为每个模型显示当前预算来源（自动估算、人工校准、直接放行或服务直通）和数值。管理员可手动校准 CPU、内存、GPU 槽位/显存及上下文、线程、批量、输出上限，校准对话框会显示自动默认预算并据此预填字段，内置模型的对话框还显示当前节点容量；保存前会提示人工预算将覆盖自动估算，校准过的模型可在对话框内或列表里一键恢复默认预算；应用托管的模型（Image Studio、V-Voice、ML Server、V-Sub）按上游 URL 和原生模型名保存准入资源覆盖，不改动应用自己的执行器，其自动默认预算取自执行器注册的资源。选择“不做限制（直接放行）”后，该模型核对上游后直接转发，不申请许可、不排队、不做资源准入；应用模型也可通过“直接放行”单独放行，便于测试。在“模型与上游”展开上游，点击“放行与路由”，勾选“直接放行”后保存。通过 API 操作时，将上游 ID 作为单个 URL 路径段编码，例如 `v-scheduler%2Follama-qa`。在上游页把某个上游设为直接放行时，该上游下的所有模型会自动继承直接放行，不再逐模型校准，模型页会标明“直接放行（上游）”；托管上游的该设置仅管理员可开启。字段、默认值和审计事件见[控制器契约](docs/api-contract.md#模型预算校准与单模型放行)。

在已同步源码的 Linux 构建机执行 `cargo test --locked --manifest-path backend/Cargo.toml --test builtin_ollama -- builtin_ollama_acceptance --exact --ignored`，验证 Ollama 自动登记、私有凭据、聊天与流式输出、向量、重排、停止确认和重启恢复。测试使用独立 PostgreSQL、内部 Docker 网络和模拟模型端点。用 `SCHEDULER_TEST_RUNTIME` 指定本地兼容的 Scheduler 镜像，按需用 `SCHEDULER_TEST_PG_IMAGE` 指定预载的 PostgreSQL 镜像。

192 的已实测 CPU 小模型预设使用固定的本地 Ollama 标签，保留原模型与全局默认值：Qwen2.5 0.5B q2（896 MiB）与 all-minilm 22m（512 MiB），每次计算预算 4.5 核、GPU 为 0，上下文 512、输入最多 16 KiB、生成最多 128 tokens。它们通过同一模型仓库卡片、统一网关和真实 Scheduler 许可管理，取消后须取得原生停止证明；不把该实测预算套用到其他权重、硬件或并发设置。详见[统一接入指南](docs/application-integration.md#calibrated-local-models)。

V-Voice 混合绑定同时包含旧语音审批和新音乐输入边界时，双方显式协商 `mixed_input_limits_version=1`，旧兼容模型由受信任审批单独列出；缺少限制不会自动取得豁免。详见[自动绑定契约](docs/v-voice-auto-binding.md#原生模型输入边界)。

### 启动状态与地址迁移

网关 `/healthz` 为进程存活，`/readyz` 为内置模型目录就绪状态；两者均免鉴权。首次发现返回 `503 MODEL_CATALOG_INITIALIZING`，不会提前给出“没有模型”的成功空列表。管理页面显示自动更新的发现/后端故障提示。控制器准入（含响应正文）的三秒超时使用独立 `SCHEDULER_ADMISSION_TIMEOUT`，资源不足仍保留具体 429 业务码，详见[错误契约](docs/api-contract.md)。

新客户端统一推荐 `v-scheduler`；HybRAG、V-Sub 的受限绑定按能力协商迁移并保留凭据与 revision 单调性。旧版本和显式兼容配置继续按原契约工作，不覆盖公共模型目录、用户模型选择或原生运行设置。

内置 Ollama 权重更新和删除会先核验驻留卸载及未释放预约；有排队、执行或下载任务时返回 409，请在任务结束后重试。自动资源绑定按当前原生模型大小核对；未完成绑定返回 `503 MODEL_BINDING_PENDING`，不会沿用旧权重的预算。旧 Model Hub 或直接操作原生管理端口的写入方，应先停止该模型并确认卸载，再变更共享权重；进程内互斥不覆盖外部写入方。

驻留设置和模型关联管理使用与调度管理相同的 VOS 管理员校验；普通用户只能查看和取消自己的等待请求，不通过用户名推断管理员权限。

### 应用统一生命周期接入

新应用可通过调度 API `POST /integrations` 登记已批准执行器，再按响应间隔调用 `/integrations/heartbeat`；`GET /integrations` 统一查询应用心跳、节点采样和批准预算。节点由 VOS App 内置组件采集，无需用户手工部署 Agent。申请停止使用 `/permits/{id}/stop`，原生执行端确认退出及卸载后通过 `/permits/{id}/stopped` 回执；不因失联或超时释放预约。已有应用自动绑定兼容保留，未实现此协议不宣称已支持统一停止。完整字段、身份、重试、预算审批和异步取消见[统一接入指南](docs/application-integration.md#unified-lifecycle)。

### 执行应用的自动生命周期

支持该协议的 V-Voice（含配乐）、V-Sub、Desensitize、Image Studio 在 VOS 安装及可信绑定后自动登记批准执行器、维护应用心跳。无需用户部署 Agent，节点遥测继续由本应用采集。节点管理的「应用统一接入」同时显示节点新鲜度、预算、同步执行及异步任务；「停止并卸载」或「取消」只有在执行端确认原生退出和模型卸载后才释放预约。已确认回执保存在执行应用私有目录，重启后可重试；未知停止继续占用预约。调用方 V-ChatCut、HybRAG 不重复申报执行端资源。详见[统一流程](docs/application-integration.md#unified-lifecycle)。

V-Voice 自动绑定与其他执行应用一样，使用本机新鲜心跳中的当前容量核验校准预算；启动时尚未发现 GPU 不会永久阻止后续自动接入。节点停用或遥测过期仍拒绝建立绑定。

重启后，V-Scheduler 会先恢复调度服务。旧 V-Voice 绑定超过当前批准的节点预算或引用已移除的节点时，V-Voice 等待自动重新校验。管理员可在「节点管理 → 应用统一接入」检查节点及批准预算，确认语音模型就绪后重试转写。许可和转写 API 契约保持不变。


### 任务优先级与协作让出

向本应用的推理接口发送请求时，可选传入以下请求头：
`X-VScheduler-Priority: background|interactive|high`、
`X-VScheduler-Preemptible: true|false`、
`X-VScheduler-Allow-Preemption: true|false`、
`X-VScheduler-Force-Admission: true|false`。
默认后台优先级，三个开关均关闭。抢占需要当前任务同意让出且新任务允许抢占；
原生执行退出、模型卸载确认前仍占用预算。同步调用停止后由调用方决定是否重新提交，
不会自动重放。强制尝试须携带当前管理员的 Bearer 身份，由 V-Scheduler 核验，
不突破批准预算、停止屏障或至少 1 GiB 内存余量；凭证不写入任务。
完整流程见 [V-Scheduler 统一接入指南](https://github.com/ictrektech/V-Scheduler/blob/main/docs/application-integration.md)。

异步 Image Studio 可声明 `scheduling.preemptible:true`，原生进程确认退出后
使用新的 attempt/fence 从头重跑；同步请求仅停止，不自动重放。
任务 API 使用 `scheduling` JSON 对象，统一推理入口使用上述请求头。
统一内存节点可显式设置 `safety_reserve.memory_mib: 1024`；未配置的节点继续
使用自动安全余量。强制尝试由管理员授权并留有审计。
试聊中的强制尝试开关依据已验证的 VOS 调度管理身份显示；网关 Key 管理身份不等同 VOS 管理员。

Image Studio 声明可重跑能力后，Scheduler 为新的执行策略建立独立的已校准执行器身份，
在空闲时迁移绑定并保留预算、共享目录和凭证；不会覆盖管理员对旧执行器的编辑或禁用。

在已同步的构建机上设置 `SCHEDULER_TEST_RUNTIME` 为已载入的 V-Scheduler 运行镜像，
从 `backend/` 运行 `cargo test --locked --test image_policy_migration image_restart_policy_migration_acceptance -- --exact --ignored`，可验证
旧策略升级、空发现期间的管理员禁用保护、显式恢复后的身份迁移及预算/凭证保留。
该隔离协议测试使用临时 PostgreSQL、Rust 协议模拟服务及控制器。测试审批只用于隔离环境。

自动绑定继续保留旧执行端严格校验的兼容地址；新应用的公开接入仍推荐使用
`v-scheduler`。执行策略迁移等待已有排队任务完成或取消，避免旧任务失去执行器。
未发生抢占的命令保持旧结构，严格校验旧协议的执行端可继续处理默认任务。

应用身份以 `userinfo` 核验；正式入口为 `v-scheduler`，旧 host alias 和已保存的兼容地址继续有效；不能用普通用户或其他应用代替执行应用身份。

GPU 槽位是调度并发计数，不是独立显存。统一内存预算只计一份：Thor 的 SenseVoice、Kokoro 和 CAM++ 使用实测的 4 GiB 共享内存预算；较大语音与音乐模型使用各自校准。192 的 CPU 语音记录为 1.75 GiB、GPU 并发计数 0，不因统一内存就自动改为 GPU 执行。

网关的管理员权限通过同一 VOS 的 `user/check` 核验角色、启用及删除状态；仅凭用户名或普通用户令牌不能开启强制尝试。

语音绑定的恢复与安装使用数据库内当前已批准的节点预算，不再用旧启动文件二次否决。已落盘但尚未安装进内存的 revision 会自动恢复；预算缩减仍须重新通过当前节点校验，停止证明与原许可不变。

V-Voice 0.0.26 沿用 0.0.25 的原生运行时和已核验预算，支持识别与说话人组合分别绑定已批准执行器；组合调用仍由主任务的联合校准预算准入。

V-Voice 0.0.28 沿用 0.0.27 的正式接入地址、模型审批与资源预算；本次只增加等价运行时的版本兼容记录，不新增模型或放宽资源限制。


### 原生应用统一等待准入

原生执行端通过 POST /scheduler/api/v1/permits/wait 申请准入，JSON 为 {"request":原 permits 请求,"wait_seconds":30}；默认等待 30 秒，X-VScheduler-Queue-Wait-Seconds 可设为 0..300，0 表示立即尝试。等待只保存身份与顺序，不预约模型权重，不启动或重放推理；超时返回 429 QUEUE_TIMEOUT。V-Voice、Desensitize、V-Sub 在本地执行锁之前进入统一队列，同一已批准原生进程只保留一条执行通道；不同进程的实际副本分别预算。授权强制请求先行，其后按本次任务优先级、等待老化和到达顺序执行。其他应用申请资源不会无条件卸载空闲 Ollama，只有内存不足才请求卸载，确认停止后才释放预算。

### Provider 预设、模型能力与 Jev

上游管理复用统一 provider 预设：已有供应商不重复添加，新增 Google Gemini、Mistral AI、Groq、Cerebras、Deep Infra、Fireworks AI、Together AI、NVIDIA NIM、Hugging Face Inference Providers、Venice AI、Ollama Cloud、TypeSafe / Jev。预设只提供名称、地址和协议；模型 ID 从上游探测，不固定易过期的模型版本，密钥仍由网关私有保存。自定义地址和原有配置继续可用。Chat Completions 兼容协议会复用现有 Responses / Messages 转换，而不是假设供应商都提供原生接口。

模型编辑、逐模型上游配置、单模型注册使用有限能力和接口复选框。缺失元数据的普通聊天模型默认 `chat` / `completion` 与 `chat_completions`，也适用于重启后读取的旧配置，保证 Harness 能发现；显式接口优先，Embedding、图像、语音、决策模型不会自动变成聊天模型。`vision`、`tools` 依据上游真实能力自动识别或手动校正，上游扩展标记保留，不静默删除。

Jev 使用 `typesafe` 协议，默认 Base URL `https://api.typesafe.ai/v1`。原生模型列表按 `models[].name` 读取；网关通过 `POST http://v-scheduler:8080/v1/systemone` 转发 `model`、`state`、`questions`、`assets` 等字段，保留原生 answers、概率、置信度、usage 和 TypeSafe 功能头。支持用户配置的中转 Base URL，但必须实现同一原生协议。模型能力为 `decision`、接口为 `systemone`，不会假冒聊天模型出现在 Harness 的聊天模型列表；工作台可选 System One 输入 JSON 测试，不支持流式。详见 [统一接入指南](docs/application-integration.md#provider-与模型能力声明)。

参考：[OpenCode providers](https://opencode.ai/docs/providers/)、[DeepSeek Harness](https://github.com/deepseek-ai/deepseek-harness)、[TypeSafe System One](https://docs.typesafe.ai/api/system-one)、[TypeSafe 模型列表](https://docs.typesafe.ai/api/list-models)。

Ollama 模型能力自动从原生 `/api/show` 读取，包含视觉、工具、推理和 embedding 等能力；内置实例和新 `ollama` 协议上游共用识别逻辑，旧手动兼容上游通过 `/api/version` 识别。手工修正的元数据随状态持久化，刷新不会覆盖；可用模型编辑页「重新识别上游能力」恢复自动识别。识别不会加载权重，详见统一接入指南的 Ollama 小节。

注册 API `/api/v1/registrations` 同样支持 Ollama 能力自动识别、单模型/模型子集、逐模型覆盖与 Jev 原生协议。心跳只续租，元数据改变以同一 service_id 重注册；参见统一接入指南「模型注册 API 与自动能力识别」。

### v-YuE2 原生接入

v-YuE2 可通过固定 VOS 可信绑定取得独立 submitter 与实测 executor，Go broker 在原生引擎启动前等待许可，终态确认进程组退出后释放；不额外叠加 gateway/Agent 层。未校准的硬件、模型或设置保持拒绝。详见 [固定应用绑定](docs/application-auto-binding.md#v-yue2-原生-broker)。

已添加的模型可以单独设为公开、私有或继承上游。应用内「API 文档 → 应用接入」提供 VOS 身份、公开直调及两种推理协议的示例。已批准节点可用自己的 worker 凭据查询 `GET /api/v1/workers/{id}/resources`，读取批准容量、预约、剩余预算和实时采样。见[统一接入指南](docs/application-integration.md)。

### Auto 自动选模型

新增「Auto 自动选型」页面：管理员勾选真实模型及上游实例，设置档位和策略；同一份配置也支持网关 `GET/PUT /api/v1/auto-routing` 与候选目录 `GET /api/v1/auto-routing/candidates`。默认本地规则无需额外模型，可选本地 Ollama System One 决策模型或云端 Jev；本地分类经过资源准入并在回答前卸载，云端分类需单独开启外发许可。OpenRouter 原生 Jev 可使用已有 Key。 OpenAI Decisions 可通过 `gpt-6-luna` 作为原生决策分类器，模型目录展示「决策」能力，网关提供 `POST /v1/decisions`。

调用 `POST /v1/chat/completions`，设置 `model=auto`；`POST /api/v1/auto-routing/test` 查看候选过滤和选型原因。界面同时支持测试选型、真实调用与流式验证。候选白名单、身份隔离、能力、上下文和原有 permit/队列仍然生效；没有合格候选不放宽到其他模型。详细 API/cURL、配置替换与 revision、Jev 和会话说明见 [Auto 接入指南](docs/auto-routing.md)。

### 应用计算控制 API

应用注册算力时可选登记 `controls[].start_url/stop_url`（仅停止时省略 start_url），由 V-Scheduler 在资源准入后直接启动，在停止/卸载证明核验后释放预约。新增 `POST /scheduler/api/v1/integrations/executions`，支持同一幂等键不重复启动、结果未知保留预约与自动请求停止、重启后继续处理原 nonce；未登记控制 API 的应用保持兼容。管理员可在「节点管理 → 应用统一接入」启动计算及停止。详见 [控制 API 接入指南](docs/application-compute-controls.md)。

`v-YuE2` 原生计算按固定应用身份直接申请许可，不增加网关或 Agent 层。AMD Q8 的实测审批、8 CPU / 8 GiB RAM / 6 GiB 显存预算及输入边界见[应用自动绑定](docs/application-auto-binding.md#v-yue2-原生-broker)；未匹配硬件与完整运行设置时保持拒绝。

Auto 路由方式可选本地规则（默认）、请求类型、上下文大小、聊天模型分类器和 Jev/System One；前三种不运行额外模型。云端分类从已添加的上游模型选择，单独授权，不占本地 GPU 预算；界面与 API 参数见 [Auto 接入指南](docs/auto-routing.md#选择路由方式不必运行分类模型)。

网关协议适配重建 multipart、二进制或 JSON 请求体时，会先移除客户端原来的 Content-Type，再发送与新 body 匹配的单一类型；覆盖 ML Server 文本/图片 embedding、离线 ASR 和 Image Studio 输入上传。普通透传请求及上游响应保留原 MIME，文件二进制不变；调用方无需修改标准 SDK 或 curl 表单请求。


### VOS 应用组、模型与上游及原生 Provider

展开 VOS 应用组中的「V-Scheduler」，可直接从平台导航进入各子页。「模型与调用 → 去配置上游模型」也可打开「模型与上游」；按上游或应用来源分组，支持按模型名、网址、能力搜索。来源展开后可修改连接、可见范围、路由权重、并发与放行，模型设置中保留元数据、能力、接口、预算校准和单模型放行。任务优先级仍由每次请求携带，不是模型优先级。「权重管理」保留下载、更新、选中文件、推理后端及原共享目录；`#upstreams` 旧入口转入统一工作区，`#model-hub`、所有 API、host alias 和端口保持不变。节点与 Auto 路由收于「高级管理」，关于和语言始终可见。窗口高度不足时，可在左侧导航内向下滚动。「模型与上游」可从不可用的非 Ollama 后端提示直达对应推理服务，查看状态后自行决定是否启动。Ollama 模型可按需加载。

一处配置后，VOS 内应用通过 `http://v-scheduler:8080/v1` 按原身份、可见范围和调度策略共享模型。厂商预设对照 dsh 去重补齐，同地址同鉴权的别名合并，独立地区或计费产品保留。自定义地址与已有上游配置不会被自动修改。

`protocol=pi` 沿用原有供应商、地址和凭据字段。Scheduler 使用 Rust 完成原生供应商鉴权、协议转换和上游请求，采用目录中各模型支持的工具、图片、推理和流式能力。网关身份、路由、并发和资源许可仍适用，请求取消时会关闭上游连接。

原生凭据可用已有 API Key，或在高级连接配置中填写 provider 专属 `provider_credentials` JSON（含 `env` 或已授权 OAuth 凭据）。运行时自动刷新 OAuth，按所有者和连接凭据隔离，私有文件权限为 0600，管理 API 不回显；本版不提供网页登录授权向导。原生模式使用内置目录及供应商支持的动态发现，目录不等于账号已授权；可选轻量调用验证权限。自定义模型 ID、远程图片 URL 或原样扩展参数请继续使用透明代理。完整字段、限制、provider 配置及例子见[统一接入指南](docs/application-integration.md#native-provider-runtime)。

Bedrock 的代理在该连接的 `provider_credentials.env` 中设置。`HTTP_PROXY` 和 `HTTPS_PROXY` 按上游地址的协议选用，`ALL_PROXY` 提供默认代理，`NO_PROXY` 指定直连主机。自定义上游仅支持 HTTP/1.1 时，可设置 `AWS_BEDROCK_FORCE_HTTP1: "1"`。

Rust WebAssembly 负责管理界面、网关请求参数、试聊响应和 API 契约渲染。浏览器通过静态模块连接 VOS、执行网络请求并更新界面。镜像与发版工作流用相同的 Rust 入口生成资源。使用上面的 `scheduler-browser-test` 直接验证同一次构建的 Wasm 文件。

开发验证可在同步后的构建机上执行 `cargo test --locked --manifest-path backend/Cargo.toml`，覆盖原生供应商目录、协议、TCP 取消、错误脱敏、订阅凭据及 Bedrock 签名。浏览器构建和回归按上文执行。


### 服务心跳与自动移除

手工添加的上游/单个模型为持久配置，没有心跳租约。主动发现的应用和内置推理后端按现有发现周期检查健康，不可用时从上游与模型目录移除，恢复后重新发现；权重管理仍可修复对应后端。应用注册使用 `heartbeat_timeout_seconds`（默认 90 秒，兼容旧 `ttl_seconds`），按响应的 `heartbeat_after_seconds` 发送心跳；中断后自动移除，`healthy:false` 可立即报告下线。心跳携带完整注册快照时，短暂掉线或 Scheduler 重启后自动恢复同一 `service_id`；只发简短心跳的旧客户端收到 `REGISTRATION_REQUIRED`/404 后按原契约重新注册。不存在留在界面等待用户处理的“租约到期”上游。目录下线不会释放仍在执行的资源预约，停止证明规则不变。详见统一接入指南的服务心跳流程。


### 登录状态自动恢复与诊断日志

VOS iframe 在平台登录仍有效时后台取得应用 OAuth 凭据，之后通过应用 `refresh_token` 续期，避免空闲后再次依赖已过期的平台 `authorize/confirm` JWT。并发请求共享一次刷新，401 最多重试一次；平台切换用户或退出时废弃旧凭据和未完成的授权，防止错用旧身份。凭据仅保存在内存，不写入浏览器日志或存储。

推理队列、统计、许可列表、应用后端、SSH 节点与 Key 管理在 VOS 会话轮换期间保留已读数据并自动恢复。认证过期、自动重试等技术事件集中在「高级管理 → 诊断日志」，不再把 `ExpiredSignature` 等原始异常弹到业务页面。短暂认证异常保留已加载内容并自动恢复；日志只保留当前浏览器会话的时间、阶段、安全错误码和次数（最多 200 条，可复制/清空），不含 token、密钥、URL 或原始响应。真正的权限不足、模型/服务配置错误仍按业务操作处理，不把上游 API Key 失败当作浏览器登录过期重试。

上游界面和模型列表按服务地址原顺序显示域名或 IP，已有 API 模型 ID 继续有效。 Auto 选型、试聊、预算编辑及用量页面也优先显示目录名称。模型行的「调用方式」可复制该模型的 cURL 示例。所有上游和分节点的网关示例、试聊均使用目录完整模型 ID（如 modelinfer/模型名、ollama-node-节点ID-角色/模型名），无需 X-VRouter-Upstream。旧请求头仍可用。Console 使用分享页的服务模型 ID，Token Mesh 使用「我的模型」中的 ID。接口不变。其他指定上游的示例使用 `X-VRouter-Upstream` 和原生模型 ID。

模型工作台保留每个上游自己的模型条目与设置，即使多个上游提供相同模型 ID；推理发现目录仍去重并按原有路由选择。内置视频结构化来源名称随界面语言完整切换，用户自定义名称和接口 ID 保留。

V-Voice 自动绑定按 0.0.22 的地址契约边界选择正式 `v-scheduler` 地址，新版本不会回退到旧别名；显式 `canonical-v-scheduler-v1` 能力声明优先。地址兼容与模型版本校准分别核验，不因版本变新自动授予预算，原有身份和停止证明保持。

自动接入会核对应用回执中的 `configured=true` 与当前 `binding_revision`，不再只以 HTTP 200 判断成功。旧回执、未配置和无效响应继续重试；应用版本号变化不改变已验证的地址、身份和预算，执行设置变化仍须匹配校准。


### Models.dev 目录与现有调用层

供应商预设统一来自 Models.dev，内置离线快照并每 6 小时更新；来源、日期和哈希见 [metadata README](providers/models-dev/README.md)。网络不可达或数据无效时保留现有目录。`GET /api/v1/provider-catalog` 与 `GET /api/v1/provider-catalog/{provider}` 为管理页面和应用提供供应商及能力元数据。

现有 `protocol=pi` 连接使用 Rust 的原生厂商协议和鉴权，兼容供应商继续通过 OpenAI 或 Anthropic 接口接入。界面区分原生供应商与兼容协议。目录条目描述已知模型，实际可调用范围由供应商账号和区域决定。

上游主动返回的能力及手工覆盖优先；缺少声明时，可由所选 Models.dev 供应商补充已知聊天模型能力。兼容服务没有 `/models` 接口（404/405/501）时可使用其目录模型，不把真实 401/403 鉴权失败隐藏成成功。Ollama、Jev、权重管理、资源调度、端口和共享目录保留原行为。

Auto 是虚拟聊天模型。具备 Auto 调用权限的应用从 `/v1/models` 获取 `auto` 后，直接向 `/v1/chat/completions` 传入 `model: "auto"`。默认采用均衡策略和本地规则，空候选配置自动使用可见聊天模型；指定候选后保留其能力档位限制。云端许可和资源准入保持生效，无可用候选返回 503。旧 `enabled` 字段不再作为开关。详见 [Auto 路由](docs/auto-routing.md)。

管理员可在「高级管理 → Auto 自动选型 → Auto 访问 Key」或「模型与上游 → Auto → 模型设置」生成多把具名 Auto 专用 Key 并逐把撤销。生成后，按弹窗填写局域网 Base URL、API Key 和模型 ID `auto`。配置专用 Key 后匿名访问关闭，VOS 登录和个人 Key 继续可用。Auto 专用 Key 只在公开候选中选型，最后一把有效 Auto Key 失效后恢复原有访问方式。详见 [Auto 专用 Key](docs/auto-routing.md#auto-access-key--auto-专用-key)。

自动候选池的排序指标相同时，使用已核验绑定中的原生权重大小优先选择占用较小的模型，未知大小后置；不根据模型名称猜测规模，不改变手工候选的排序或能力档位，也不绕过实际资源准入。

Auto 卡片提供「配置候选与策略」入口，作为内置路由显示，不再显示普通上游的发现状态或服务地址。管理客户端可读取 Auto 模型条目的 configuration_url/candidates_url，通过 GET/PUT `/api/v1/auto-routing` 配置同一份策略；OpenAI Decisions 在「结构化决策分类器（OpenAI Decisions／System One）」中选用，API classifier 仍为 systemone。

发布时可设置 `SCHEDULER_IMAGE_TAG_SUFFIX=auto87` 再运行原有 `build_image.sh --sheet ...`，生成 `arm_YYYYMMDD_auto87` / `amd_YYYYMMDD_auto87` 独立标签，避免 VOS 拉取同名日期标签时覆盖刚构建镜像的引用；Feishu 仍由脚本记录完整标签。

镜像构建入口由 Rust 发布工具执行，构建机需提供 Cargo、Docker Buildx 和 tar。用 `--dry-run` 核对架构、Feishu 工作表和镜像标签。正式执行会验证镜像内的前端、推理目录和服务二进制，推送并检查注册表清单，再将标签写入选定工作表并读回确认。

镜像发布前检查文件系统层数，最多 120 层，为 Docker 的可写层保留空间。若 `--application-only` 的基础镜像已接近上限，请去掉该参数并在对应架构构建机上做完整构建。此检查只影响镜像发布流程，应用 API 保持兼容。

Auto 支持 Anthropic Messages（`POST /v1/messages`），可选原生 Anthropic 或由网关转换到 Chat Completions 的候选模型。普通和流式请求示例见应用内「API 文档 → 应用接入」。

Auto 选用 Ollama 时默认关闭隐式思考，让输出 token 用于正文。OpenAI Chat Completions 客户端可显式传入 `reasoning_effort` 以使用模型支持的思考模式。

## 安装后管理个人和模型 API Key

在「模型与上游 → 调用方式」选择局域网 Key 直连、VOS 登录或 VOS 内部。登录用 POST /v1000/user/login 获取 data.access_token，经 /api/com.ictrek.v-scheduler/v1 调用。个人或模型 Key 直连网关 /v1。本机 ML Server 自动按节点容量建立默认绑定，初始内存预算为 4 GiB，可在模型设置调整。试聊排队时显示位置。503 SCHEDULER_BINDING_MISSING 表示请求未排队，请核对节点、资源与服务状态。接口和权限不变。

先进入 Bash（fish、zsh 请先运行 bash），安装 jq 和 curl。已有 VOS_TOKEN 可直接执行模型命令。否则任选一种登录，命令原样复制。交互登录按提示输入账号和密码（不回显）。脚本登录由环境注入 VOS_USERNAME 和 VOS_PASSWORD。看到 VOS login OK 后在同一终端调用。自签名证书需先信任或设置 VOS_TLS=(--cacert /证书实际路径)。

交互登录｜整段照抄。出现 username 时输入 VOS 用户名，出现 password 时输入密码（不显示）。保留 $user、$pass 和 @-。

脚本登录｜在运行脚本的环境中设置两个变量。VOS_USERNAME 填 VOS 用户名，VOS_PASSWORD 由密钥管理工具注入登录密码。env. 表示读取环境变量，变量名不带这个前缀。命令里的 env.VOS_USERNAME 和 env.VOS_PASSWORD 原样保留。

登录成功后在同一个 Bash 窗口运行。VOS_TOKEN 已自动填入，保留 $、花括号和 VOS_TLS[@]。

运行前设置 API_KEY，例如 export API_KEY='你的密钥'。只替换单引号里的“你的密钥”，填个人 Key 或当前模型的访问 Key。下方命令中的 API_KEY 和符号都保留。

由调用应用在容器环境中设置 ACCESS_TOKEN，值为上方说明的凭据。命令中保留 ACCESS_TOKEN 和所有符号，全程无需人工输入。

模型、上游和节点参数已按当前选择生成。试跑可保留示例文本，正式调用时换成你的内容。只有看到 <vos-host> 时才需要将它连同尖括号换成 VOS 主机地址。接口和权限不变。

文件上传时保留 @，替换后面的文件名。V-Voice 合成示例使用默认音色，输出到当前目录的 speech.mp3，会覆盖同名文件。Image Studio 的 Jetson Thor、Orin 和 CPU 配置自动匹配原有校准记录，仍需硬件与执行参数一致。升级时旧自动执行器缺失的编解码槽位、NPU 槽位和输入带宽按 0 处理，不改变已设限额、手动停用状态或 API。已校准的本机模型仅在支持参考图时提供编辑示例。收到 422 IMAGE_PARAMETERS_NOT_CALIBRATED 时请核对节点校准参数或改用文生图。把 asset_id 的 example 换成视频标识，把 video_path 的 /data/example.mp4 换成 ML Server 可读的数据目录内路径或可访问的视频 URL。

应用间非交互调用。在 VOS 容器网络中，由调用应用注入 ACCESS_TOKEN（VOS 用户令牌或已授权的网关 Key）。保留变量名，无需在终端登录。

界面顶栏「API Key」支持生成、列出和撤销个人 Key。模型设置中的「模型访问 Key」可为所选模型生成多把具名 Key、设置有效期并逐把撤销。已有 Key 升级后继续有效。 由 VOS 应用身份注册或配置的模型，由当前 VOS 管理员签发并管理专用 Key。 V-Voice 执行位置查询被拒绝时，模型列表和 Key 管理继续使用当前 VOS 登录会话。生成或设置成功后，可复制 OpenAI 兼容客户端需要的局域网 Base URL、API Key 和完整模型 ID。通过远程入口访问 VOS 时，将 Base URL 的主机改为客户端可达的局域网地址。外部 Agent 仅填写 V-Scheduler 的 Key 即可推理；VOS token 鉴权继续支持。个人 Key 跟随所属 VOS 用户的模型权限，模型 Key 仅授权指定模型；Key 不能管理配置。

public 模型支持无 Key、有效 Key 和任意 Key；无效凭据只获得匿名 public 权限。private 模型仍须有效用户身份或被授权的 Key。`POST/GET /api/v1/api-keys`、`DELETE /api/v1/api-keys/{id}`、`GET/POST/DELETE /api/v1/models/access-key` 和旧版 `PUT` 均使用 VOS 账户 token。注册模型时可通过 `access_key` 和 `model_access_keys` 同时配置模型访问 Key；厂商 `api_key` 仍只供访问上游。完整示例见[统一接入指南](docs/application-integration.md#api-key安装后的生成设置与修改)和应用内「API 文档 → 应用接入 → API Key 设置与修改」。

### Complete API documentation

[Full API index](docs/api-reference.md) and [unified application integration](docs/application-integration.md) cover registration, scheduling/direct admission, node heartbeats and resource budgets, model visibility/capabilities, personal/model keys, Auto configuration, selected-file downloads and stop receipts. The application API tabs ship the same contracts. Missing/invalid resource bindings now return specific 503 business codes; registration alone does not approve a model budget.

Registration `scheduler.mode=direct` is now an input alias for the same persisted `routing.direct` setting used by the upstream UI. The API response and UI reflect one value. New model keys are named, can expire independently, and coexist with existing keys. Generated secrets are shown once. Custom secrets are not echoed. Legacy PUT and registration continue to manage the legacy key. See [full request/response examples](docs/api-reference.md#model-key-response-behavior--模型-key-返回值).

网关管理 API 的成功响应使用具名 JSON Schema（包括注册/心跳分支、public/private、路由策略、Auto、个人与模型 Key、驻留和等待队列）。上游创建返回 201，删除上游/注册返回 204 无正文。应用内网关与调度 API 展开后可查看路径/查询参数、嵌套请求及各状态响应字段，不再只列状态码；接口说明按运行版本提供。`cargo run --locked --manifest-path ictrek.app/tools/package-tools/Cargo.toml -- verify-api-documentation .` 同时检查中英文请求/响应结构和管理接口成功响应覆盖。

推理 API 同时补全 OpenAI/Anthropic 普通与流式、Responses、embedding、rerank、决策、图像和音频的公共请求/返回契约；原生资源透传明确标注上游依赖及原始状态/媒体，不承诺不存在的统一成功包络。文档门禁校验本地 Schema 引用、中英结构及主协议字段覆盖。Key 的生成/自定义/轮换/撤销、公开任意 Key、私有隔离和 VOS 身份另以临时服务真实调用验证，测试后清除临时注册和 Key。

English readers can use the [complete API integration handbook](docs/api-reference.en.md) for canonical/compatibility addresses, VOS and Key permissions, full Key lifecycle, registration policies, nodes/resources/heartbeats, queue priority, confirmed stopping, weight management and both chat protocols. Field-level contracts remain in the in-app explorer and the linked versioned OpenAPI documents.

## 模型适用领域

模型注册、编辑与 API 支持共享的多选适用领域，默认通用；可新增自定义分类，并通过原子批量 API 设置多个模型。Auto 每次按步骤领域和复杂度重新选型，保留资源准入与工具续轮连续性；领域不改变能力或访问权限。刷新/重新注册省略字段时保留已有设置。[界面及 API 示例](docs/model-domains.md)。

模型与上游的「速度趋势」按并发数单独显示同一模型与上游的总吞吐估算（token/s），并分别显示最近流式调用的生成速度和首 Token 等待，生成速度不含首字等待，两张图按调用序号等距排点，悬停可查看该次调用的序号、数值、单位和完成时间。参见[模型速度趋势与 API（中英）](docs/model-speed.md)。

已登记的计算节点对所有已认证的 VOS 应用可见。应用可以按固定 Profile 使用发布清单中的镜像，通过 V-Scheduler 将后端部署到匹配的 SSH 节点或 VOS 集群成员。部署、端口分配和生命周期参见[应用后端部署 API](docs/application-backend-deployment.md)。

「模型与上游」为 Image Studio 模型分别显示主节点和每个可调用的计算节点。点所在行的「测试」或「调用方式」，请求固定走该节点。主节点沿用本机调用，远端使用 VOS 用户 token 并传入该行部署的 `compute_deployment_id`。「测试」会查询任务结果，成功后显示任务编号和执行节点。

节点管理遇到调度服务重启或 VOS 会话暂时失效时，会保留已读取的节点和部署记录，并自动恢复读取。写入操作仍需由用户提交，API 地址和请求格式保持原样。

管理员可在「节点管理 → 应用后端」查看节点和固定 Profile、提交部署参数并管理部署。资源、SSH 节点和集群列表使用主机名显示同一设备，IP 与 Profile 各自展示。VOS 会话恢复、SSH 定期复验和读取失败提示见[节点管理与连接状态](docs/node-management.md)。

推理应用登记的模型可由 VOS 管理员在「模型与上游 → 模型访问 Key」生成、设置或撤销专用 Key。该 Key 归签发管理员管理，仍只授权所选私有模型。公共模型可直接调用。

`POST /v1/responses` 兼容说明。Chat 转换接受省略 include、null、空数组或只含 reasoning.encrypted_content 的字符串数组。转换响应无加密推理项，其他选择项或格式无效时返回 400 INVALID_REQUEST。需要加密推理上下文时使用原生 Responses 上游。

在 `POST /v1/chat/completions` 和 `POST /v1/messages` 中，V-Scheduler 兼容扩展 include 可省略，也可填 null、空数组或只包含 reasoning.encrypted_content 的字符串数组。网关在转发前移除此字段，响应不包含 Responses 推理项。其他选择项或格式无效时返回 400 INVALID_REQUEST。

### 模型能力和放行设置

在「模型与上游 → 添加单个模型」填写模型 ID，可直接设置模型类型、模型能力和支持接口。添加上游后可在探测列表逐个设置。API 使用 POST /api/v1/upstreams 的 models 数组，每项填写 id，可选 kind、capabilities、endpoints 和 metadata_override。手动添加或已注册的模型在「模型设置 → 编辑元数据」修改，API 使用 PATCH /api/v1/models，填写模型目录中的 model 和 upstream_id。只有上游所有者或管理员可以改。kind 为 chat、embedding 或 unknown，capabilities 和 endpoints 是字符串数组，未声明时沿用探测或按协议推断。注册模型的能力覆盖在重新注册后保留，metadata_override=false 立即恢复最近注册声明。注册模型的可见范围随上游。管理员可从上游已放行的模型行进入「放行与路由」，取消勾选并保存。API 使用 PUT /api/v1/upstreams/{id}/routing 的 direct=false，影响该上游下所有模型，单模型放行使用 PUT /api/v1/model-routing。

从「API Key」生成个人 Key 后，结果区显示可复制的局域网 Base URL 和完整 Key。使用该 Key 查询 `GET /v1/models` 并选择可见的模型 ID。生成和查询接口契约保持一致。

应用可通过 `application-backend-v1` 接入同一套节点部署、权重传输和异步任务协议。安装包声明发布镜像，worker 声明模型能力，权重校验后 Scheduler 登记执行器，实测校准可覆盖预算。请求在所选节点排队，等待资源和后端空闲。应用通过 `GET /backend-deployments/{id}/models` 查询可选的模型、节点和执行器。平台接口和接入流程见[应用后端部署](docs/application-backend-deployment.md)。

应用登记模型时可在 `POST /backend-deployments/{id}/models` 提交可选 `budget`。按模型设置 CPU 毫核、内存 MiB 和 GPU 显存 MiB，响应 `data.resources` 返回实际预算。省略字段时使用校准或部署默认值。 / Set optional per-model CPU, host memory, and GPU memory in the same registration API. Omitted fields inherit calibration or deployment defaults. Read the effective budget in `data.resources`.

无共享挂载时的目标节点目录、分块上传、续传和校验见[跨节点模型权重传输规范](docs/model-weight-transfer.md)，也可从「API 文档 → 跨节点模型权重传输」下载。

在「节点管理 → 节点与权限 → SSH 算力节点」添加或编辑节点时，可选择优先只读 NFS、直接复制权重，或「复用目标节点 Model Hub（无需 NFS）」。本地复用需先在目标机启动 Scheduler 节点后端或匹配 Profile 的 VOS V-Scheduler，再准备权重。应用后端只读挂载 `/modelhub-shared/export/hf`、`/modelhub-shared/export/ms` 和 `/modelhub-shared/ollama/models`。管理 API `POST /managed-nodes` 和 `PUT /managed-nodes/{id}` 分别用 `app_model_hub_local` 和 `app_model_hub_nfs` 表示本地复用与 NFS。新节点默认 NFS，两个字段同时省略的编辑保留原设置。已有应用后端停止并重新启动后应用挂载设置，部署私有卷保留。使用过共享权重的模型需要重新准备。

选择「复用目标节点 Model Hub（无需 NFS）」后立即检查后端。缺少可用后端时，点击弹窗中的「去部署」。部署就绪后返回节点设置，检查通过才可保存。新节点可先登记连接，再部署。

Selecting Reuse target Model Hub (no NFS) immediately checks the backend. If no usable backend is found, choose Go to deployment in the dialog. When the deployment is ready, return to node settings. Saving requires a successful check. For a new node, register its connection before deployment.

删除单个 Image Studio 远端模型时，使用 `DELETE /backend-deployments/{id}/models/{model_id}`。该操作要求部署所属应用或管理员身份及支持删除的 Worker。存在活跃任务时返回 `BACKEND_TASKS_ACTIVE`。清理失败后可重试同一请求，期间该模型停止新任务准入。成功回执的 `data.deleted_transfers` 为本次移除的目标传输记录数。

「API 文档 → 跨节点模型权重传输」单独列出共享探测、复制续传、权重校验、模型登记和删除等接口，并提供[权重传输规范](docs/model-weight-transfer.md)下载。

For OCR on a Scheduler-managed Ollama node, prepare the weights through the existing node transfer API and call the dedicated non-streaming OCR endpoint. The controller selects the node's Ollama QA runtime and supplies a bounded context on cold start. [Remote node API](docs/remote-ollama.md)

应用使用节点配置和实际挂载决定权重来源。主节点校验和发布后，NFS 分节点直接使用同一只读版本。自管节点通过目标 Model Hub 下载。切换配置时暂停旧登记的新准入，等在途任务结束后重建挂载。应用按就绪回执登记模型。

Application backends follow the configured node policy. Primary NFS uses the read-only verified revision, and node-managed Model Hub downloads run on the selected node. During a policy change, existing jobs finish before mounts are changed and apps register the models that become ready. See [the weight transfer API](docs/model-weight-transfer.md).

VOS 管理员可在「模型与上游 → V-Voice → 分节点模型设置」选择「直接放行」或「取消放行」。通过 PUT /api/v1/model-routing 操作时，分节点的 model_id 使用目录中的完整 v-voice/<model>@deployment-<id>。开关仅影响该部署尚未分配的转写任务。放行后仍校验节点状态、执行器预算和硬资源上限。

A VOS administrator can enable or cancel direct admission in Models & Providers → V-Voice → the deployment row’s Model settings. With PUT /api/v1/model-routing, pass the complete v-voice/<model>@deployment-<id> catalog alias as model_id. The policy applies to transcription tasks for that deployment awaiting assignment. Node readiness, executor budgets and hard resource limits still apply.


## 参考图许可自动绑定

参考图许可由 Scheduler 自动绑定下发：匹配标定中 reference_allowed=true 的模型进入排序后的 reference_models；省略或 false 默认不授权，非布尔值产生 invalid reference approval。异步绑定始终携带该数组，同步绑定不携带。该服务间字段不改变任务、许可或远端登记 API，接收应用须支持它才可使用参考图。可在「节点管理 → 应用统一接入」检查接入与预算，并在「API 文档 → 应用接入」查看契约。

Scheduler automatic binding sends reference-image approval: models with reference_allowed=true in matching calibrations enter the sorted reference_models array. Omitted or false means no approval; non-boolean values produce invalid reference approval. Asynchronous bindings always include the array; synchronous bindings omit it. This service-to-service field does not change task, permit or remote registration APIs. The receiving application must support it to use reference images. Check integration and budgets in Node management → Unified application integration; read the contract in API documentation → Application integration.

## 节点监控依赖自动准备 / Automatic monitoring dependencies

在「推理部署 → 节点监控」添加节点或点击「部署 / 重新部署」后，系统复用节点管理中保存的连接和权限：先使用节点已有镜像，缺失时自动下载到内置镜像中心，再分发并启动监控。计算节点无需访问外网。「部署进度」显示下载、分发和具体错误；恢复连接后在当前页面重新部署即可。首次下载需要主节点能访问镜像源，已有镜像可离线复用。

In Inference Deployments → Node Monitoring, adding a node or clicking Deploy / Redeploy uses the connection and permissions saved in Node Management. Existing node images are reused; missing dependencies are downloaded into the built-in image service, delivered to the node, and started automatically. Compute nodes need no Internet access. Deploy Progress shows download, delivery and concrete failures. Restore connectivity and redeploy on the same page. First downloads require upstream access from the primary; cached images can be reused offline.

Jetson 节点的 GPU 监控部署会自动使用节点已有的 NVIDIA 驱动库。已有部署报 20734 时，请在节点监控中点击「部署 / 重新部署」，并确认 GPU 指标可用。监控接口、字段和权限保持不变。

GPU monitoring on Jetson uses the node’s installed NVIDIA driver libraries automatically. If an existing deployment reports 20734, select Deploy / Redeploy in Node Monitoring and check that GPU metrics are available. The monitoring endpoints, fields and permissions are unchanged.

See [node monitoring API and recovery](docs/node-management.md#monitoring-dependencies).

内置公共监控镜像在原站下载失败后，自动使用镜像中心目录中的匹配镜像源重试，镜像名称不变。自定义镜像不会自动使用公共镜像源；取消下载后不再换源。

If the upstream fails, bundled public monitoring images retry matching mirrors from the built-in catalog without changing image names. Custom images do not use public mirrors automatically; cancelling a download stops fallback.

### 监控镜像节点传输 / Monitoring image delivery

监控依赖通过节点管理的镜像传输模块，经已登记的 SSH 或本机通道导入 Docker。目标节点只需 Docker，不要求安装 socat、skopeo 或配置不安全镜像仓库。主节点镜像仓库可保持回环监听，无需绑定宿主机 IP；API 路径、字段和权限不变。

Monitoring dependencies use Node Management’s image transfer module and the saved SSH or local channel to load Docker images. Target nodes only need Docker: socat, skopeo and insecure-registry configuration are unnecessary. The controller registry can keep its loopback binding without depending on a host IP. API paths, fields and permissions are unchanged.

创建节点后自动准备和分发监控镜像，列表优先显示登记名称。Docker Hub 不可达时，可从 VOS 应用设置填写「节点监控 Docker Hub 加速源」。详见[节点管理](docs/node-management.md#节点名称和首装镜像--node-name-and-first-deployment)。

Node creation starts monitoring image preparation and delivery, and node lists prefer the registered name. Set **Node Monitoring Docker Hub Mirror** in VOS app settings if Docker Hub is unreachable. See [Node Management](docs/node-management.md#节点名称和首装镜像--node-name-and-first-deployment).

### 推理部署本地反代 / Inference deployment local proxy

在「推理部署 → 新建或编辑部署 → 服务接入」启用本地反代。自动模式预填空闲端口，保存 0，启动时重新绑定，预览不占用端口。管理员使用 VOS Bearer 令牌请求 GET /inference/runtime/deployments?suggest_port=true，列表数据中 suggested_port 为整数，0 表示探测失败或已满，省略该布尔参数或传 false 时不返回此字段。升级时将旧的 10 或 101 端口映射改为 62000-62019 或其他连续 20 个空闲宿主机端口。原固定端口 33330–33339 按偏移迁至 62000–62009，其他越界端口改为自动分配，保留开关。请按详情页的新地址更新客户端。每个生命周期阶段执行前，MODELINFER_NODE_IB_HCA_LINK_UP 取本次部署全部节点物理链路为 LINK_UP 的同名 RDMA 设备交集，以逗号分隔，不带前导等号，例如 roceP2p1s0f1,rocep1s0f1。无共同设备或探测失败时传空字符串。MODELINFER_NODE_IB_HCA 保留各节点手动配置。

In Inference Deployments → Create or edit deployment → Service access, enable the local proxy. Automatic previews an available port, saves 0 and binds again on start. A preview does not reserve a port. With an administrator VOS Bearer token, GET /inference/runtime/deployments?suggest_port=true adds integer suggested_port to the list payload. Zero means full or unavailable. Omitting the boolean or passing false omits the field. On upgrade replace the old 10- or 101-port mapping with 62000-62019 or twenty consecutive available host ports. Fixed ports 33330–33339 move to 62000–62009 by offset. Other out-of-range fixed listeners switch to automatic without changing the enable flag. Update clients with the URL in Details. Before each lifecycle stage, MODELINFER_NODE_IB_HCA_LINK_UP contains only identically named RDMA devices with a LINK_UP physical port on every deployed node, comma-separated without a leading equals sign, for example roceP2p1s0f1,rocep1s0f1. No overlap or a failed probe yields an empty string. MODELINFER_NODE_IB_HCA retains the per-node manual setting.

在「推理部署 → 详情 → 接入配置 → 端口设置」选择自动分配或手动指定。自动模式预览监听端口，启用反代且部署运行时才实际分配，优先保留当前监听，否则在 62000–62019 跳过占用端口。手动端口冲突时请换端口或选择自动。局域网使用页面显示的反代访问地址和模型服务凭据。 管理员使用 VOS Bearer 令牌。GET /inference/runtime/deployments/{id}/access?suggest_port=true 返回 local_proxy.suggested_port（整数，0 表示无可用端口或探测失败，省略可选布尔参数时不返回该字段）。PUT /inference/runtime/deployments/{id}/local-proxy 提交 JSON，enabled 为必填布尔值，port 为整数，0 自动，62000–62019 手动，省略或 null 保持原设置。active_port 为实际监听端口，published_port 为宿主机映射端口，未运行时均为 0。绑定失败请检查 last_error。 编辑表单或选择文字时，后台轮询会延后更新界面。结束编辑并取消选择后即可查看最新状态。此行为不改变 API。使用页面显示的反代访问地址，COMFYUI 使用根路径，OpenAI 服务使用部署配置的路径前缀。客户端需能访问 VOS 主机对应的 TCP 端口。默认宿主机映射为 62000–62019。若安装时端口冲突，在 VOS 配置中填写 20 个连续空闲端口，例如 62200–62219。详情页会显示映射后的端口，后端服务仍使用自身的原端口。

In **Inference Deployment → Run details → Access configuration**, enable the local proxy and select automatic allocation or a listening port from 62000 through 62019. Use the displayed proxy URL from a client that can reach the mapped TCP port on the VOS host. The host range defaults to 62000–62019. If a host port is occupied at installation, configure 20 consecutive free TCP ports, such as 62200–62219. The display uses the mapped port. ComfyUI uses the root path, and OpenAI services use the deployment’s configured prefix.

In Inference Deployments → Details → Access configuration → Port settings, choose Automatic or Manual. The preview does not reserve a port. When the deployment runs with the proxy enabled, Automatic keeps its listener or binds an available port in 62000–62019. If a manual port is busy, change it or select Automatic. Use the displayed reverse proxy URL and model service credentials on the LAN. Use an administrator VOS Bearer token. GET /inference/runtime/deployments/{id}/access?suggest_port=true returns local_proxy.suggested_port (integer, 0 if unavailable or probing failed, absent when the optional boolean flag is omitted). PUT /inference/runtime/deployments/{id}/local-proxy accepts JSON with required boolean enabled and optional integer port (0 automatic, 62000–62019 manual, omitted or null preserves the setting). active_port and published_port are the listener and mapped host port, both 0 when inactive. Check last_error for binding failures. While editing or selecting text, background polls defer view updates. Leave the field and clear the selection to see the latest status. This does not change the API.

Read the proxy state with `GET /inference/runtime/deployments/{id}/access` and configure it with `PUT /inference/runtime/deployments/{id}/local-proxy` and body `{"enabled":true,"port":0}`. These paths are relative to the Scheduler management API root and require the VOS administrator Bearer token. `port` is the desired listener (0 or null uses automatic allocation on creation; an omitted/null port in PUT keeps the current setting). `local_proxy.active_port` is the live listener, and `local_proxy.published_port` is the mapped host port. Both are 0 when inactive. `local_proxy.target` is the upstream and `last_error` explains bind or configuration failures. Ports outside the published listener range are rejected. Requests to the TCP proxy use the model service's own authentication, including its API key when required.

The embedded image registry and Image Hub are started and supervised directly by the Scheduler Rust executable. The registry keeps the same storage and published port. For the legacy PGV handoff, copy the `/usr/local/bin/v-scheduler` binary from the installed Scheduler controller container to the VOS host and run `sudo ./v-scheduler prepare-pgv` on that host. The tool requires Docker access and permission to write the Scheduler App Storage directory.

## 来源节点镜像 / Source images

镜像仓库 → 来源节点镜像。选择主节点或在「推理部署 → 节点监控」登记的 SSH 节点，搜索镜像名，点击「导入」。同名标签内容不同需确认「更新导入」，已同步和无法比较的标签不可覆盖。主节点本机需开启宿主机访问与 host PID 模式。远程导入需内置推理服务、SSH 和 Docker 管理权限。主节点暂存一份归档，任务结束自动清理。

In Image registry → Source images, select the primary or an SSH node registered under Inference deployments → Node monitoring. Search for a tagged image and select Import. Confirm Import update for changed tags. Identical or protected tags cannot be overwritten. Local inventory requires host access and host PID mode. Remote import requires the embedded inference service, SSH and Docker administration privileges. Allow space for one temporary archive on the primary. It is removed when the task ends.

VOS admin Bearer · JSON · `/api/com.ictrek.v-scheduler/scheduler/api/v1/image-hub/runtime`

VOS 管理员 GET /registry/image-sources 无参数，data 为 SSH 节点数组，id、name、host、status 均为字符串。GET /registry/host-images 可选查询参数 node_id（26 位节点 ID，省略为本机）。data.enabled 为布尔值，items 为数组。POST /registry/host-images/import 传 JSON，原样提交 reference（标签全名）、id（sha256 镜像 ID）、registry_id（仓库配置摘要，新标签省略或 null）和同一个 node_id（本机省略）。size 为字节数。state 为 new、updated、current 或 protected，仅前两种允许导入。返回 data.task_id。GET /tasks/{id} 查看进度，POST /tasks/{id}/cancel 停止。远程导入无总时限，SSH 连续 300 秒无输出中止，不自动重试。HTTP 200 时检查 code，0 成功，20801 刷新列表重选，20806 检查 SSH、sudo、Docker 和主节点磁盘。

VOS admin only. GET /registry/image-sources takes no parameters and returns SSH nodes in data (id, name, host, status are strings). GET /registry/host-images accepts optional query node_id (26-character ID, omit for local). data contains enabled (boolean) and items (array). POST /registry/host-images/import as JSON with the same reference (tagged name), id (sha256 image ID), registry_id (registry config digest, omit or null for a new tag) and node_id (omit for local). size is in bytes. Only new and updated states are importable. current and protected are read-only. Returns data.task_id. GET /tasks/{id} for progress or POST /tasks/{id}/cancel to stop. No overall deadline for remote imports. SSH stops after 300 seconds without output. No automatic retry. On HTTP 200 check code. 0 means success, 20801 requires a refreshed selection and 20806 calls for checking SSH, sudo, Docker and primary disk space.

`POST /registry/host-images/import` — `{"reference":"alpine:latest","id":"sha256:<host-digest>","registry_id":null}`

### 任务管理、状态与统计 / Task management, status and statistics

在「资源与任务 → 状态与统计 → 应用任务上报」按应用、节点、相机或健康状态搜索。巡检失败的推理部署会显示故障，若提示容器未运行且自动重启关闭，确认没有请求后停止部署，编辑自动重启策略为「除非手动停止」并重新启动。未确认原执行已停止时，调度器保留预约，防止重复执行。

Use Resources & Tasks → Status & statistics → Application task reports to inspect reports. For a stopped container with automatic recovery disabled, confirm the deployment is idle, stop it, select **Unless manually stopped** in the deployment editor and start it again. See the [CV guide](docs/cv-task-scheduling.md) and [API reference](docs/api-reference.md) for input locality, streams, retry fencing and dependent shards.


#### 通用任务管理 / General task management

在「资源与任务 → 任务管理」点击状态、应用或节点筛选已加载任务，选择任务名称查看事件和执行记录。按状态取消、重试或删除已停止的记录。「状态与统计」分开展示业务上报与近 24 小时的执行统计。仅上报不会创建任务。转写、索引、视觉等任务都可接入，执行需要已登记的执行器。打开「API 文档 → 任务调度与状态上报」查看接入示例、权限和错误处理。接口与权限不变。

In Resources & Tasks → Task management, filter loaded jobs by status, app or node. Select a name to inspect events and attempts. Cancel, retry or delete stopped records as permitted by state. Status & statistics separates business reports from 24-hour execution statistics. Reporting alone does not submit work. Transcription, indexing and vision jobs all use registered executors. Open API docs → Task scheduling and status reports for examples, permissions and troubleshooting. API contracts and permissions are unchanged.

#### 页面统计 / Page totals

节点管理分别显示 SSH 节点总数、在线、离线及未绑定 SSH 的集群成员。权重管理按已加载的本地模型统计就绪、下载中和失败数量。镜像仓库分别统计仓库、标签和宿主机镜像。搜索和筛选只改变这两个页面的列表。宿主机镜像数为「—」时，检查宿主机访问权限和连接。统计复用已有接口，API 和权限不变。

Node management shows total, online and offline SSH nodes and cluster members without an SSH binding. Model weights summarizes ready, downloading and failed local models. The registry counts repositories, tags and host images separately. Filters on these inventory pages affect the lists only. If the host image count is unavailable (—), check host access and connectivity. These summaries use the existing APIs and permissions.

## 分节点模型设置 / Deployment controls

在「模型与上游」展开应用，按执行节点找到目标行。速度趋势显示该执行器最近 30 次成功任务从分配到结束的耗时，不含排队时间。模型设置中的元数据、领域和访问 Key 以所选模型标识为准。标注共享的设置影响同一模型的所有部署。应用无须管理网关 Key，未提供可独立调用的部署标识时不能用共享 Key 限定节点。

管理员可在模型设置中校准部署预算，保存后对下一次分配生效，恢复默认只清除预算覆盖。直接放行仅跳过软压力检查，仍检查授权、权重、并发和硬容量。普通注册沿用上游和模型设置。管理员注册时可用 scheduler.app_id 分组（1–128 位字母、数字、点、下划线或连字符），delegated 模式用 scheduler.executor_id 关联已批准的远端执行器和同名模型，不按模型名猜测节点。

控制器 /api/v1（网关转发 /scheduler/api/v1），管理员 Bearer 令牌，JSON。GET /deployment-policies 返回 data.items，每项含 app_id、deployment_id、executor_id、model_id、node_id 字符串，direct 为布尔值或 null（继承），mode 为 automatic 或 calibrated，capacity、default_resources、resources 分别是节点容量、默认和生效预算。GET /deployment-policies/{executor_id}/history 返回 data.items，按结束时间倒序列出 time（带时区）和 duration_ms（毫秒），无记录为 []。

PUT /deployment-policies 必填从列表复制的 executor_id、deployment_id、model_id，另选一项 direct（true/false）、restore（true）或 resources。示例 {"executor_id":"app-remote-example","deployment_id":"example","model_id":"demo","direct":false}。resources 须含整数 cpu_millicores、memory_mib（均大于零）、gpu_slots、gpu_memory_mib（均非负，显存需 GPU），不得低于原 GPU 槽位或超出可用容量。成功返回 data.executor_id。401 重新登录，403 检查管理员权限，409 刷新绑定，422 检查字段及容量，503 稍后重试。

In Models & Upstreams, expand the application and find the execution node. Speed trends show the last 30 successful attempts for that executor, from assignment to completion, excluding queue time. Metadata, domains and access keys apply to the selected model ID. Shared settings affect all deployments of the same model. Apps do not manage gateway keys. A shared key cannot pin a node without a separately callable deployment ID.

Administrators can calibrate a deployment budget in Model settings. Changes apply at the next assignment. Restore defaults clears only the budget override. Direct admission skips soft pressure checks only. Approval, weights, concurrency and hard capacity still apply. Regular registrations retain upstream and model controls. Administrators may group registrations using scheduler.app_id (1–128 ASCII letters, digits, dots, underscores or hyphens). In delegated mode scheduler.executor_id links an approved remote executor to the matching model. Names alone never select a node.

Use an administrator Bearer token and JSON at controller /api/v1 (gateway /scheduler/api/v1). GET /deployment-policies returns data.items with string app_id, deployment_id, executor_id, model_id and node_id, boolean direct or null (inherit), mode automatic or calibrated, and capacity, default_resources and resources for node capacity, default and effective budgets. GET /deployment-policies/{executor_id}/history returns data.items newest first, each with time (zoned timestamp) and duration_ms (milliseconds), or [] when empty.

PUT /deployment-policies requires executor_id, deployment_id and model_id copied from the list plus one of direct (true/false), restore (true) or resources. Example {"executor_id":"app-remote-example","deployment_id":"example","model_id":"demo","direct":false}. Supply integer cpu_millicores and memory_mib (positive), gpu_slots and gpu_memory_mib (nonnegative, VRAM requires a GPU) in resources. Preserve the original GPU slot minimum and stay within available capacity. Success returns data.executor_id. For 401 sign in again, 403 check admin rights, 409 refresh bindings, 422 check fields and capacity, 503 retry later.

SSH 分节点使用主节点 NFS 时，GET /backend-deployments/{id}/model-hub 会核对宿主机和容器实际挂载。挂载丢失时暂停分配（BACKEND_RUNTIME_PENDING）。执行中任务结束后，控制器重新挂载并按需重启受影响的算力容器。若持续不可用，请检查主节点 NFS 导出、网络和副节点挂载权限。接口字段不变。

For SSH nodes using primary NFS, GET /backend-deployments/{id}/model-hub checks the actual host and container mounts. A missing mount suspends assignments (BACKEND_RUNTIME_PENDING). Once active attempts drain, the controller remounts storage and restarts the affected compute container if needed. If unavailable, check the primary NFS export, network and worker mount permissions. API fields are unchanged.

### 手动复制权重 / Manual weight copies

在「权重管理 → 本地模型」中，HF/MS 支持手动拷入 export/{hf|ms}/组织/仓库/current，也可将 current 设为指向仓库内 snapshots/版本 的相对软链接。复制期间保留 .incomplete 标记，完成后移除并点击「同步磁盘」，或等待约 60 秒。卡片与「查看文件」按当前版本可见文件的字节数统计，忽略缓存、临时文件和越界链接。空目录不会就绪。首次切换版本时，原实体目录保存在同级 .manual-<UUID>，文件系统不支持原子交换时保留原目录并报错。

POST /api/v1/models/sync 无请求体，重新核算已登记的 HF/MS 模型大小。目录缺失、为空或 current 链接失效时，同步会保留 HF/MS 记录并标为 failed，大小归零。用 GET /api/v1/models?status=all 可查看，默认就绪列表不再返回该模型。恢复原路径和有效文件后再次同步会自动恢复就绪，不会自动改用旧快照。synced、hf_added、ms_added、ollama_added 仅计新增模型。GET /api/v1/models 的 size 与 GET /api/v1/models/files?model_id=ms%3A%2F%2Forg%2Frepo 的 total_size 均以字节为单位。接口字段和权限不变。

In Weight management → Local models, copy HF/MS files into export/{hf|ms}/org/repo/current or use a relative current symlink to snapshots/revision inside the repository. Keep an .incomplete marker during copying. Remove it and click Sync disk or wait about 60 seconds. Cards and file lists count visible bytes in the active version, excluding caches, temporary files and unsafe links. Empty directories are not ready. The first version switch preserves a physical current directory as a sibling named .manual-<UUID>. If atomic exchange is unsupported, the original stays in place and the switch fails.

POST /api/v1/models/sync takes no body and refreshes existing HF/MS sizes. If the directory is missing or empty, or current is invalid, scanning keeps the HF/MS record as failed with size 0. GET /api/v1/models?status=all includes it, while the default ready list excludes it. Restore the original path and files and scan again to recover automatically. Older snapshots are not substituted. synced, hf_added, ms_added and ollama_added count new registrations only. GET /api/v1/models returns size in bytes, matching total_size in GET /api/v1/models/files?model_id=ms%3A%2F%2Forg%2Frepo after scanning. Fields and permissions are unchanged.

### Image Studio · 校准策略 / Calibration policies

Image Studio 在匹配的节点、硬件和任务类型下优先使用原生模型 ID（含 @变体）的专属校准；没有专属条目时使用公共校准。公共策略 model_parameters={"policy":"application"} 由 Image Studio 按模型目录选择量化、VAE 等运行参数，不要求沿用 sd-turbo 的设置。模型须已上报且权重就绪。模型与上游 → Image Studio → 测试可验证调用。图片生成单批 1 张，最多 50 步，Thor 和 AMD CUDA 最大 1024×1024，Orin 和 ARM CPU 最大 512×512，公共策略关闭高清放大。422 超限时按报错中的字段、请求值和上限调整。专属严格条目仍校验完整参数。绑定接口 POST /api/v1/scheduler/binding 通过 reference_models 授权本机参考图。分节点注册返回的 model_limits.reference_allowed 仅在布尔值为 true 时允许公共策略使用参考图。GET /api/v1/compute/placements 的 has_reference 为 null 时可选参考图，为 false 时仅文生图。已有分节点注册需重新同步以获取新策略。接口地址和认证方式不变。

Image Studio uses the exact native model ID (including @variant) first, then a shared calibration for matching hardware, profile and task. With model_parameters={"policy":"application"}, Image Studio selects quantization and VAE settings from its catalog. Models must be advertised and weights ready. Use Models & Upstreams → Image Studio → Test. Shared image generation allows one image, up to 50 steps and no high-resolution pass. Maximum dimensions are 1024×1024 on Thor and AMD CUDA, 512×512 on Orin and ARM CPU. For HTTP 422, check the named field, requested value and maximum. Strict overrides still compare the full parameter set. POST /api/v1/scheduler/binding grants local reference access via reference_models. For remote application policies only model_limits.reference_allowed=true permits reference images. GET /api/v1/compute/placements returns has_reference=null for optional references and false for text-only generation. Sync existing remote registrations again to apply new rules. Routes and authentication are unchanged.

## 推理阶段并行执行 / Parallel inference stages

在「推理部署 → 新建或编辑部署 → 高级设置 → 阶段节点顺序」为独立的权重切分选择 `pre-start` →「全部节点并行」。卡片顶层可声明 `lifecycle-order: {pre-start: parallel}`，部署可用 `{"lifecycle_order":{"pre-start":"parallel"}}` 覆盖。所有节点完成后才进入下一阶段。详见[接口说明](docs/api-reference.md#推理部署的阶段节点顺序)。

In **Inference deployments → Advanced settings → Node order by stage**, set `pre-start` to **All nodes in parallel** only for independent work. The next stage waits for every node. See the [deployment API](docs/api-reference.en.md#node-order-by-inference-stage) for overrides and reset behavior.

## 运行进度与日志 / Live progress and logs

镜像仓库 → 来源节点镜像 → 导入，打开「任务」查看阶段、镜像层计数和导入进程读写量。「查看日志」显示工具输出。总量未知时显示活动条，进程读写量包含临时文件和重复读写，不能当作镜像大小或完成比例。

推理部署 → 详情 → 运行与步骤 → 查看步骤，展开正在执行的阶段。各节点按尝试次数分别显示标准输出和错误输出。页面定时更新，滚到日志底部可跟随新内容，向上翻阅可暂停跟随。脚本没有输出或自行缓存时需要等待，Python 脚本可用 python -u 及时输出。

VOS 管理员使用 Authorization: Bearer `<VOS_TOKEN>`。在 /api/com.ictrek.v-scheduler/scheduler/api/v1/image-hub/runtime 下调用 GET /tasks 或 GET /tasks/{id}。用导入返回的 task_id 替换 {id}。data.tasks[] 或 data 中的 progress_detail 包含 phase、layers_done 和 percent（0–100，未知为 null）。process_read_bytes 与 process_write_bytes 为当前导入进程的累计读写字节数，重试重新计数，无法采样或旧任务为 null。

GET /api/com.ictrek.v-scheduler/scheduler/api/v1/inference/runtime/deployments/{id}/runs/{run_id}/logs 使用同一管理员凭据。替换部署和运行 ID，可用 stage、node_id 筛选。data.data[] 按节点和 attempt 返回快照。running=true 时 stdout、stderr 各显示最近 64 KiB，finished_at 为空串，exit_code=-1 为占位。完成后 running=false，同一 id 返回最终退出码及各流前 256 KiB。truncated 表示有截断。运行中预览仅驻留内存，刷新请替换同一行，不要追加整个快照。

Image Registry → Source images → Import. Open Tasks for the phase, layer count and process I/O. View logs shows tool output. An indeterminate bar means the total is unknown. Process I/O includes temporary and repeated reads and writes. It does not measure image size or completion.

Inference → Details → Runs and steps → View steps. Expand a running stage for stdout and stderr by node and attempt. The page polls automatically. Scroll up to read or return to the bottom to follow new output. Silent or buffered scripts may take time to print. Use python -u for unbuffered Python output.

VOS administrators send Authorization: Bearer `<VOS_TOKEN>`. Under /api/com.ictrek.v-scheduler/scheduler/api/v1/image-hub/runtime use GET /tasks or GET /tasks/{id} with the returned task_id. In data.tasks[] or data, progress_detail includes phase, layers_done and percent (0–100 or null if unknown). process_read_bytes and process_write_bytes count bytes for the current import process, reset on retry and are null for unavailable samples or older tasks.

GET /api/com.ictrek.v-scheduler/scheduler/api/v1/inference/runtime/deployments/{id}/runs/{run_id}/logs uses the same administrator credentials. Substitute deployment and run IDs. Optional filters are stage and node_id. Each data.data[] snapshot identifies a node and attempt. While running=true, stdout and stderr each show the last 64 KiB, finished_at is empty and exit_code=-1 is provisional. Once running=false, the same id returns the final exit code and first 256 KiB per stream. truncated signals clipping. Live previews are memory-only. Replace rows by id when polling.

### Remote Ollama cold starts / 分节点 Ollama 首次加载

分节点 Ollama 首次加载 NFS 权重时，读取位置、映射驻留页或进程主缺页计数增加会延长等待。默认 5 分钟是加载无活动时限。下载有新增字节就继续，连续无进展默认 120 秒后重试。若停滞，请检查节点的共享挂载与读取权限。调用端也需允许长请求。

When a remote Ollama runner loads NFS weights, advancing file offsets, resident mapped pages or major page faults renew the wait. The default five minutes measure load inactivity. Downloads continue while bytes advance and retry after 120 seconds without progress by default. If stalled, check the share and read permissions on the node. Allow long requests in your client.

See API documentation → Remote Node Backends. The administrator endpoints `POST /api/v1/ollama-nodes/{id}/runtime/{role}/start` (qa, embedding, rerank) and `POST /api/v1/ollama-nodes/{id}/downloads` retain their request, response and authentication contracts. The runner owns `OLLAMA_LOAD_TIMEOUT`. Download inactivity uses `OLLAMA_PULL_SLOW_WINDOW_SECONDS`. The former minimum-speed setting no longer triggers retries. Upgrade the serving Ollama image on each worker as well as the controller.

### GitHub Actions 发布到 VOS 应用商店

在干净的 main 上运行 `ictrek.app/scripts/update_version.sh patch`。打包任务使用飞书凭证，从 PGV 最新公开 Release 解析依赖。GitHub Release 创建后，源工作流把应用 ID、标签、来源和包摘要写入同版 `vos-publish.json`，仅表示已申请上架。重试可从 main 运行 VOS Pull Package Release，填写不带 v 的版本，保持 `build_package=false`。已有请求必须与当前安装包一致。

由 [vos-publisher](https://github.com/ictrektech/vos-publisher/actions/workflows/publish.yml) 维护商店凭证并完成上架。每小时第 9、39 分钟自动扫描近 48 小时的请求，急需上架时运行 `scan`。超过窗口可选择 `publish`、V-Scheduler 和不带 v 的版本。以集中工作流确认 stable 版本和回下载字节一致为成功。上传结果不确定时先使用 `verify`，禁止覆盖已有版本。源仓库不需要持有商店令牌。

### 备份与恢复 / Backup and restore

创建备份时，口令下方的两项可分别点击文字切换。「包含上游凭据」控制模型上游的 API Key 等认证信息，「包含节点登录密码和私钥」控制节点登录凭据。两项默认勾选。计算代理注册记录随节点配置备份。升级自动保留已识别的 compute agents 迁移和注册记录，无需删除数据库历史。备份接口参数保持不变。

Under the password fields, click either label to toggle it independently. Include upstream credentials covers provider API keys. Include node passwords and private keys covers node logins. Both default to on. Node backups include compute agent registrations. Upgrades preserve recognized compute agents migration history and registrations automatically. The backup API parameters are unchanged.

管理员在抽屉打开「备份与恢复」。使用至少 12 字符的独立口令，把加密的 .vsb 下载到本地或写入所选卷的公共子目录。节点登录密码、私钥和上游凭据默认包含，可分别关闭。个人和模型 Key 保留原验证记录、归属及过期状态，仍需对应的 VOS 用户。自定义环境变量和脚本按原文保存，请勿分享口令。权重管理 → 本地模型 → 导出权重可单独导出未加密 TAR，公共目录中的文件可被其他用户读取。

离线迁移前选择同时打包权重和镜像，确认各项成功。仅记录来源的模式需要可用的下载源。备份包括推理部署及仓库中的镜像，未部署的目录条目只保存配置。恢复前安装兼容的 V-Scheduler 和数据库，停止任务及部署，备份目标环境，确认暂存空间充足。上传本地包或选择公共目录文件，分别选择包内优先（缺失时联网）、重新下载、跳过或从主机导入镜像。校验后按项导入，镜像进入主节点仓库，启动部署时按需分发。相同主键和文件会被覆盖，其他记录保留。失败时先检查逐项进度，先前已导入的大文件可能保留。重启应用、补录排除的凭据、核对节点和路径，再启动部署。暂存文件可自行删除。仅使用可信备份。

Administrators can open Backup and restore in the drawer. Save the encrypted .vsb locally or under a public volume. Keep the 12-character minimum passphrase separately. Upstream credentials and node logins are included by default and can be excluded independently. Scripts and environment variables are preserved verbatim. Personal and model keys retain owner and expiry checks. The corresponding VOS accounts must exist. Weight management → Local models → Export weights writes an unencrypted TAR. Other users may read shared files.

For offline use include both weights and images. Catalog-only entries stay in configuration. Install a compatible app and database, stop workloads, back up the target and reserve staging space. Upload a trusted archive or select a public file. Choose archive first with online fallback, download again, skip or import images from the primary host. Images go to the primary registry for distribution at deployment. Matching records and files are replaced. Previously imported assets may remain after failures. Review item progress, restart the app, restore omitted credentials and check nodes and paths before starting deployments. Remove staged files after verification.

[API reference / 接口说明](docs/api-reference.md#备份与恢复--backup-and-restore) · VOS Bearer admin · `/api/com.ictrek.v-scheduler/scheduler/api/v1/backups`

## Image Studio SSH Agent

Image Studio 的 SSH 后端由调度器自动邀请、启动和批准计算 Agent。同一目标共用一个 Agent。通过 GET /backend-deployments/{id} 查看 compute_agent，待后端 running 且 Agent ready 再登记模型。遇到 409 BACKEND_EXECUTOR_TARGET_NOT_READY 时保留已验证的 transfer_id，等就绪后重试。手动邀请仍需管理员批准，撤销后不会自动重新批准。

The scheduler invites, starts and approves one shared compute Agent per Image Studio SSH target. Check compute_agent with GET /backend-deployments/{id}. Register models when the backend is running and the Agent is ready. On 409 BACKEND_EXECUTOR_TARGET_NOT_READY retain the verified transfer_id and retry when ready. Manual invitations require administrator approval. Revocation blocks automatic reapproval.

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

Inference Deployments → Deployments → Deployment details → Inference metrics. Expose /metrics on the head server port. Start SGLang with --enable-metrics. Running deployments with unknown engines are probed again automatically. Select a time range for queues, throughput and cumulative tokens. Counters include direct traffic and reset on engine restart. TensorFold also shows context, session table and five-minute mean time to first token, queue, prefill and decode times. Idle windows have no mean. SGLang percentiles require histogram buckets. When TensorFold /metrics returns 401 or 403, the controller retries with the deployment API key. Direct samples are stored every minute by default for seven days. If Prometheus is unavailable, the chart uses direct samples and active can indicate a successful direct read. Throughput requires two samples. Check the head node port and deployment key if no samples appear. API paths and permissions are unchanged. Select Parameter details at the top right of a deployment to inspect saved card parameters, extra environment variables and execution order by name and value. Sensitive values are masked. This read-only view uses configs, extra_env and lifecycle_order from GET /inference/runtime/deployments/{id}. Defaults set internally by the process are excluded.

Models & providers → Speed trends measures gateway streams. Registered and discovered deployments default to stream_options.include_usage=true for streaming chat and text completions. Explicit false is respected. Usage comes from response usage. Speed equals output tokens minus one divided by seconds between first and last output. Missing usage or insufficient output leaves speed blank. Direct requests do not count toward personal usage.

## 内网冷启动 / Offline startup

推理部署 → 部署列表。断电重启前请确认内网 VOS、数据库、Temporal、节点、镜像和权重可用。节点服务初始化后，调度器通过内网直连 VOS 核对旧版 ModelInfer 状态。核对失败会自动重试，旧版仍在运行时不会接管。

若会话恢复提示持续出现，核对 VOS 主机和电脑日期、时间。纯内网可配置内网 NTP 并检查硬件时钟。校时后重新登录 VOS，点“重试连接”。认证失败不代表模型已停止，请先检查部署状态。

Inference Deployments → Deployments. Before restarting offline, ensure VOS, the database, Temporal, nodes, images and weights are available locally. After node initialization the scheduler contacts VOS directly to check legacy ModelInfer ownership. It retries failed checks and never takes over a running legacy service.

If session recovery persists, compare the VOS host and computer clocks. On isolated networks use local NTP and check the hardware clock. After correcting time, sign back in to VOS and retry the connection. Check deployment status before restarting a model after an authentication failure.

### VAI build notifications

GitHub Actions reports new VAI product builds to the VAI Feishu group using repository secrets `FEISHU_APP_ID`, `FEISHU_APP_SECRET` and `VAI_FEISHU_CHAT_ID`. Failures include job and step details when available, plus a link to the run. VOS store publication is reported separately by vos-publisher.

For image builds, sync `.github/vai_notify.py` with the source and install Python 3. The build host uses `~/.feishu.json` and resolves the unique VAI group unless `VAI_FEISHU_CHAT_ID` is set. Notification failures preserve the build exit code. Covered scripts: `build_image.sh`, `docker/build_image.sh`, `docker/build_gateway_image.sh`, `docker/build_rust_builder.sh`.

## 部署参数与指标 / Deployment parameters and metrics

推理部署 → 部署列表 → 编辑 → 卡片参数。展开后可按字段名称修改数字和文本，开关集中在末尾。输入时可以在数字中间插入或删除字符。检查参数后保存，放弃修改请关闭对话框。

在部署详情 → 推理指标选择时间范围，点击“历史采样”固定快照。勾选表头指标，按本地时间选起点和终点，图表随选择更新。重置选择显示全部，点“返回实时”恢复刷新。历史范围取决于监控端保留的数据。vLLM 和 SGLang 的延迟分位数按每个采样点前 5 分钟的请求汇总。时间范围控制图表跨度。空闲时仍可能有延迟值，运行请求数反映当前并发。最新采样缺失时显示短横线，历史曲线在缺失处断开。

Inference deployments → Deployments → Edit → Model card parameters. Edit numbers and text by field name. Switches appear together at the end. Insert or delete digits at the cursor. Review and save, or close the dialog to discard changes.

Under deployment details → Inference metrics, choose a range and click Sample history to freeze a snapshot. Check column headers and select Start and End by local time to redraw charts. Reset selection shows all. Back to live resumes updates. Availability depends on monitoring retention. vLLM and SGLang latency percentiles use the five minutes preceding each point. The range sets the chart span. Latency can remain visible while idle. Check running requests for concurrency. A dash marks a missing latest value and gaps interrupt the history line.

节点管理的只读集群发现兼容新旧 VOS。未配置外部清单且平台集群状态接口返回 404 时，改读内置集群管理服务，不转发用户凭据。服务未开启或不可用时，集群清单显示不可用，仍可按 SSH 登记节点。权限拒绝不会触发回退。GET /nodes 的管理员权限及请求、响应格式不变。

Node management supports both VOS cluster discovery paths. Without a configured external inventory, a 404 from the platform cluster status endpoint switches read-only discovery to the embedded cluster manager without forwarding user credentials. If disabled or unreachable, inventory remains unavailable and SSH registration still works. Permission failures never trigger fallback. GET /nodes retains its administrator requirement and request and response formats.

## 新版 VOS 的个人 Key 与节点监控

在顶部「API Key」创建个人 Key，保存只显示一次的密钥，用 Bearer 请求 GET /v1/models 选择可用模型。旧 Key 无需重建。管理操作仍使用 VOS 登录，撤销后旧 Key 失效。节点管理的本机设备指标需授予 platform:monitor:read。如设备已设置应用权限覆盖，请在原有授权中补上这项只读权限。

GET、POST /api/v1/api-keys 和 DELETE /api/v1/api-keys/{id} 的请求与响应保持不变。VOS 拒绝用户列表查询时，网关分页查询 /v1000/user/selector，按用户 ID 核实账号仍启用且未删除。该路径不授予管理员权限，也不能证明 Auto 专用 Key 等要求的管理员身份。账号不存在或 Key 已撤销返回 401，身份服务不可用返回 503。无需授予用户管理权限。

## Personal keys and node monitoring on current VOS

Open API Key in the top bar, create a personal key and save the one-time secret. Use Bearer authentication with GET /v1/models to find available models. Existing keys need no replacement. Manage keys through a signed-in VOS session. Revocation invalidates the key. Local device metrics require platform:monitor:read. If the app has an explicit permission override, add this read permission to the existing grants.

GET and POST /api/v1/api-keys and DELETE /api/v1/api-keys/{id} retain their request and response formats. When VOS denies user listing, the gateway pages through /v1000/user/selector to verify an active, non-deleted account by ID. This path grants no administrator privileges and cannot establish the administrator role required for dedicated Auto keys. Missing owners and revoked keys return 401. An unavailable identity service returns 503. Personal keys require no user management permission.

## 按列选择部署镜像

进入「推理部署 → 部署列表」，新建部署或编辑已停止的部署。选择卡片版本、执行节点和主节点，调整卡片参数。在「高级设置 → 权重、镜像与环境覆盖」点击「查看同列镜像版本」。核对镜像、权重与节点架构后保存。修改仅作用于该部署，原卡片保持不变。与原镜像一致的默认镜像参数会同步切换，手动修改的值保留。离线时可手填镜像覆盖 JSON。

GET /api/com.ictrek.v-scheduler/scheduler/api/v1/inference/images/catalog 使用 VOS Bearer 登录，无请求参数。响应 data.items[] 的 versions 为当前列所有有效日期下去重的完整镜像引用字符串数组，顶层列表仍按列展示最新日期的标签。仅在原始镜像完整地址唯一匹配一列时提供同列候选，重复归属、无匹配、查询失败均不自动替换。查看版本不会拉取镜像。保存沿用部署的 images_override、configs 字段，选择历史版本前应确认目标节点已预置或可获得镜像。

## Choose a deployment image from the same column

Open Inference deployments, create a deployment or edit a stopped one. Select the card version, execution nodes and head node, then edit card parameters. Under Advanced settings → Weight, image and environment overrides, select Find image versions in the same column. Check weights and architecture before saving. Changes apply only to the deployment. Matching default image parameters follow the selection. Manual edits are retained. Offline, enter image overrides as JSON.

GET /api/com.ictrek.v-scheduler/scheduler/api/v1/inference/images/catalog uses a VOS Bearer token and takes no parameters. Each data.items[] entry adds versions, an array of distinct full image references from valid dates in its column. The list still shows the newest date’s tags per column. Only exact, unambiguous original references offer alternatives in the same column. Missing, ambiguous or unavailable data never triggers substitution. Looking up versions does not pull images. Saving uses the existing images_override and configs fields. Check that older versions are available to the target nodes.

## Session recovery in Inference deployments

Keep the page open while VOS restores your session. Returning to the tab or reconnecting the network prompts another connection check. The deployment list and details resume updating while the form, expanded steps and log reading position stay in place. If sign-in interrupted a save, start or delete action, check the current state before submitting again. If the notice persists, open Diagnostics and review the event and stage.

The 90-day VOS consent option remembers approval for this browser, account and application. Access tokens still expire. After HTTP 401 the browser attempts renewal and retries reads without replaying deployment writes. API routes, permissions, parameters and response formats are unchanged.

从 VAI 空间打开 V-Scheduler，按提示确认 VOS 授权。等待确认期间不会重复请求。点窗口标题切换页面，取消后可点「重试连接」。接口和权限不变。

Open V-Scheduler in VAI Space and review the VOS consent prompt. Only one request stays pending. Use the window title to switch pages. After cancellation, choose Retry connection. APIs and permissions are unchanged.

## 模型卡片部署注册

在「推理部署 → 新建部署 → 服务接入」默认勾选注册。启动后到「模型与上游」查看 modelinfer 分组。所有推理引擎共用该组，每个部署保留独立上游。模型名使用 modelinfer/接入模型名，旧调用仍可用 registered/接入模型名。若另有同名普通注册服务，旧名称优先指向该服务。停止部署后可编辑并取消勾选，再启动时不会注册或被自动发现。模型卡片自动注册和手动重试使用应用身份，不提交仅管理员可设置的 scheduler 字段。部署接口和调用模型名不变。注册失败不影响推理启动，请在详情核对节点和服务地址后重试。

管理员使用 VOS Bearer 令牌，在 /api/com.ictrek.v-scheduler/scheduler/api/v1/inference/runtime 下以 JSON 提交 POST /deployments 或 PUT /deployments/{id}。可选布尔字段 register_gateway 省略或为 null 时，创建默认 true，编辑保留原值。列表和详情返回该字段，GET /deployments/{id}/access 返回 vrouter.enabled。关闭时 POST /deployments/{id}/vrouter/register 返回 20720，请先编辑启用。重复发现按部署 ID 或服务地址去重。

Automatic model card registration and manual retries use the app identity and omit the administrator-only scheduler field. Deployment endpoints and model names are unchanged.

## VOS 模型分享 / Sharing models through VOS

在「模型与上游」对单个模型开启「分享到 VOS」，点「如何调用」查看状态及命令。分享默认关闭，会消耗设备资源或上游额度。设备全部绑定账户默认可见，可在 VOS 服务限制用户和组。V-Scheduler 使用应用身份注册，无需另登录 Console。ModelInfer 部署需启用网关注册（默认开启），待健康并注册成功后，在 modelinfer 分组手动开启分享。服务接口不单独分享。优先使用 Token Mesh，在 https://token.ictrek.com/#/plaza 的设备模型按服务 ID 启用，在 https://token.ictrek.com/#/console/keys 创建 API Key，模型白名单留空（否则报 20912），设置有效期和配额。复制示例到 Bash，输入平台 Key。POST https://token.ictrek.com/v1/chat/completions 使用 Authorization: Bearer $MESH_KEY 和 JSON 字段 model（默认 vos:设备ID:服务UUID前8位:模型ID，以「我的模型」为准）、messages（对话消息数组）。对话和生图可到 https://token.ictrek.com/#/console/playground 选择模型和 Key 测试。语音、视频和自定义协议请用 Console 代理。公网代理为 https://proxy.ictrek.com:443，Console 未返回 proxy-url 时也可使用。用已绑定账号在 https://console.ictrek.com/console/profile/tokens 新建个人访问令牌，名称 v-scheduler-test，权限选 0 项，测试选 1 天，立即复制。打开 https://console.ictrek.com/console/services 按服务 ID 搜索，详情 → 配置 → api-key 即服务 Key。在「如何调用」先复制检查连接命令，再按需复制单个接口命令，在 Bash 终端依次输入 PAT 和服务 Key。语音转写需在当前目录提供 audio.wav。代理头 Proxy-Authorization: Bearer $CONSOLE_PAT，服务头 Authorization: Bearer $SERVICE_KEY。407 检查 PAT，401 重新获取服务 Key。分享 API 不变。

「模型与上游」直接打开「速度趋势」。同一上游和原始模型名沿用最近 200 次可测流式调用的速度和首 Token 等待。自动发现和正式注册共用同一部署的记录。重新登记时，新记录按相同所有者、服务地址和模型名匹配，旧记录沿用上游 ID。升级或同设备重装时保留应用数据。清除数据前先导出加密备份，恢复时合并趋势，不重复计入用量。Console 绑定由 VOS 管理，服务重启后请从 Console 重新获取服务 Key。GET /api/v1/model-speed 的参数和响应格式不变。 在「模型与上游」查看当前 VOS 用户及其 Console 账号。在 VOS 用户管理中绑定非内置管理员，以该用户登录后点「刷新绑定」。GET /api/v1/models 的 vos_binding 对非 VOS 用户令牌返回 null，否则含 username（当前用户名）、account（在线用户名或邮箱，未核实时为空串）、status（字符串）和 can_enable（布尔）。仅 bound（已绑定的管理员）可开启。builtin_admin 为内置 admin，unbound 未绑定，expired 授权过期，admin_required 缺少管理员权限，unavailable 无法核实。管理员模型行的 vos_can_enable 同步控制开关。PUT /api/v1/model-routing 开启时重新核实，无法核实返回 503，其他不允许的状态返回 403。管理员仍可关闭已有分享。绑定信息只代表当前用户，其他用户能否调用取决于 VOS 服务访问权限。 VOS 管理员使用 Bearer 用户令牌。GET /api/v1/models 返回 models[].vos_target（原样传给 model_id）、vos_shared 和 vos_standard。PUT /api/v1/model-routing 提交 JSON，必填字符串 model_id 和布尔值 vos_shared，不能与 direct 同传。true 开启，false 立即阻止新请求并异步注销。200 仅表示保存成功。轮询 GET 的 vos_shares 数组，按 target 匹配。status 为 pending 等待、active 已注册、offline 模型离线、error:数字 同步失败或 removing 注销中，注销成功后移除。失败时检查 VOS 版本、服务权限和网络。400 参数或端点错误，401 未登录，403 权限不足或模型私有，404 模型不存在，500 保存失败。

target、name、qualified、model、service_id、host、base_url、type 为字符串，依次表示目标、上游、限定名、外部模型名、服务 ID、逻辑主机、路径前缀、标准类型（空表示自定义）。enabled 为布尔值，port 为端口整数，paths 和 protocols 为路径和协议字符串数组。console 对象给出 discovery、proxy_field、proxy_auth、service_auth、key_field 和 probe 字符串模板。注册前主机和服务 ID 为空。用专用 Key 请求 GET /vos-model/v1/models 或 POST /vos-model 加 paths 中的路径，按对应推理接口传 model 和输入。401 表示密钥失效，403 表示目标或端点不符，503 表示离线。

In Models & Upstreams, turn on Share via VOS for one model and select How to call for status and commands. Sharing is off by default and consumes device resources or upstream quota. All linked device accounts have access by default. Restrict users and groups in VOS Services. Registration uses the app identity. No Console login in V-Scheduler is required. For ModelInfer deployments, enable gateway registration (on by default). Once healthy and registered, enable sharing manually in the modelinfer group. Service endpoints cannot be shared separately. Start with Token Mesh. Enable the device model by service ID at https://token.ictrek.com/#/plaza and create an API key at https://token.ictrek.com/#/console/keys with an empty model whitelist (otherwise 20912), expiry and quota. Run the copied example in Bash and enter the platform key. POST https://token.ictrek.com/v1/chat/completions uses Authorization: Bearer $MESH_KEY with JSON fields model (default vos:device:shortUUID:modelID using the first eight UUID characters, verify in My Models) and messages (chat message array). Select the model and key at https://token.ictrek.com/#/console/playground for chat or image generation. Use the Console proxy for audio, video and custom protocols. Use https://proxy.ictrek.com:443 even when Console omits proxy-url. Sign in with your linked account at https://console.ictrek.com/console/profile/tokens and create a personal access token named v-scheduler-test with no permissions and a one-day lifetime for testing. Copy it immediately. At https://console.ictrek.com/console/services search by service ID and copy api-key from Details → Configuration. In How to call, copy the connection test, then an individual endpoint example. Run in Bash and enter the PAT and service key in order. For transcription place audio.wav in the current directory. Use Proxy-Authorization: Bearer $CONSOLE_PAT for the proxy and Authorization: Bearer $SERVICE_KEY for the service. Check the PAT for 407 and retrieve the service key again for 401. The sharing API is unchanged.

Open Speed trends directly in Models & Upstreams. The last 200 measurable streams retain generation speed and time to first token for the same upstream and native model. Discovery and registration share the same deployment history. New samples match by owner, endpoint and model on re-registration. Older samples use the upstream ID. Keep app data during upgrade or reinstall on the same device. Export an encrypted backup before deleting data. Restore merges trends without counting usage again. VOS manages Console linking. Retrieve the current service key from Console after restart. GET /api/v1/model-speed parameters and response format are unchanged. In Models & Upstreams, check your VOS username and Console account. Link a non-built-in administrator in VOS user management, sign in as that user and refresh the binding. GET /api/v1/models returns vos_binding as null without a VOS user token, otherwise an object with username (current user), account (online name or email, empty if unverified), status (string) and can_enable (boolean). Only bound (linked administrator) can enable sharing. Other states are builtin_admin (built-in admin), unbound (not linked), expired (expired authorization), admin_required (insufficient rights) and unavailable (verification failed). Administrator rows include vos_can_enable (boolean). PUT /api/v1/model-routing checks again on enable and returns 503 if unavailable or 403 for other blocked states. Administrators can still disable existing shares. The account shown is yours. VOS service permissions determine who else can call the model. Use a VOS administrator user Bearer token. GET /api/v1/models returns models[].vos_target (pass unchanged as model_id), vos_shared and vos_standard. PUT /api/v1/model-routing takes JSON with required string model_id and boolean vos_shared instead of direct. true enables sharing. false immediately blocks new calls and queues removal. HTTP 200 confirms the saved choice. Poll vos_shares in GET by target. status is pending, active (registered), offline (model unavailable), error:number (check VOS version, service permission and network) or removing until removed. Errors include 400 invalid parameters or endpoint, 401 unauthenticated, 403 forbidden or private model, 404 missing model and 500 save failed.

String fields target, name, qualified, model, service_id, host, base_url and type identify the route, upstream, qualified name, external model ID, service, logical host, path prefix and standard type (empty for custom). enabled is boolean, port is an integer and paths and protocols are string arrays. console contains string templates discovery, proxy_field, proxy_auth, service_auth, key_field and probe. Host and service ID start empty. With the service key use GET /vos-model/v1/models or POST /vos-model plus an advertised path with model and its normal inference inputs. 401 means invalid key, 403 wrong model or path and 503 offline.

```sh
curl -fsS "$GATEWAY/api/v1/models" -H "Authorization: Bearer $VOS_TOKEN"
curl -fsS -X PUT "$GATEWAY/api/v1/model-routing" -H "Authorization: Bearer $VOS_TOKEN" -H 'Content-Type: application/json' -d '{"model_id":"REPLACE_WITH_VOS_TARGET","vos_shared":true}'
```

在英文界面，使用 **Share via VOS → How to call**。关闭或重启后原服务密钥失效，重新启用时从 Console 服务详情获取最新密钥。管理 API 不变。

In **Models & Upstreams**, select **Share via VOS → How to call**. After a restart or re-enabling sharing, retrieve the current service key from Console. Management API routes are unchanged.

推理部署读取存储卷和 NFS 共享时需要应用权限 `platform:storage:manage`。该权限也允许管理存储。若部署列表提示 10002，请检查 VOS 中应用的生效权限。查看列表不会修改存储配置。模型调用 API 不变。

Inference deployment needs the VOS app permission `platform:storage:manage` to list volumes and NFS shares. This permission also grants storage management. For error 10002, check the effective app permissions in VOS. Viewing deployments does not modify storage settings. Model invocation APIs are unchanged.

### 启动所需资源 / Required startup resources

在「推理部署 → 部署列表」启动时，若返回 20751，按「启动所需资源」中列出的来源和模型 ID 打开权重管理下载权重，按完整镜像名和标签打开镜像仓库拉取或导入镜像。只显示缺失项对应的入口。任务完成后返回部署列表，点击「重试启动」。启动 API 和权限不变。

If Start in Inference Deployment → Deployments returns 20751, open Model Weights to download the listed model ID from the indicated source or open Image Registry to pull or import the exact image tag. Required startup resources shows only the missing categories. When the tasks finish, return and select Retry start. The start API and permissions are unchanged.

### 后台刷新 / Background refresh

后台刷新会保留阅读位置。推理部署或镜像仓库暂时不可用时，已加载的内容仍然可见，恢复连接后可继续操作。推理指标刷新失败时会提示数据可能过期，请等待自动重试。更换时间范围会重新查询，成功返回空结果时显示暂无数据。接口和权限不变。

Background refresh preserves your reading position. If Inference Deployment or Image Registry becomes unavailable, existing content stays visible and controls resume when the connection recovers. A warning marks stale inference metrics until the next successful refresh. Changing the time range starts a new query. A successful empty response shows no samples. APIs and permissions are unchanged.
