# VOS 节点管理

## SSH 算力节点 / SSH compute nodes

VOS 登录用户可在「V-Scheduler → 节点管理 → SSH 算力节点」查看节点名称、在线状态、架构和 GPU。管理员可添加节点，填写主机、SSH 端口和用户，选择私钥或密码后点击「连接并保存」。保存前会验证连接并扫描硬件。编辑时留空的凭据继续使用保存值。点击「重新扫描」可重新连接并更新状态。使用登录用户执行扫描和容器验证；填写 sudo 密码时使用 sudo。目标账号须能访问 Docker。

「验证容器运行」会在节点上拉取 `SCHEDULER_NODE_TEST_IMAGE`（默认 `docker.io/library/busybox:1.37.0`），启动一个执行 `/bin/true` 的临时容器并清理容器。镜像会留在节点的 Docker 缓存。部署在限制外网的网络时，将该设置指向节点可访问且包含 `/bin/true` 的镜像。完成验证的节点当前可用于状态和运行环境检查。模型部署和资源准入继续由对应的部署流程负责。

Signed-in VOS users can open **V-Scheduler → Node Management → SSH compute nodes** to view node names, online status, architecture, and GPUs. Administrators can add a node with its host, SSH port, user, and private key or password. **Connect and save** verifies SSH and scans hardware before saving. Leaving a credential blank when editing retains the saved value. **Rescan** reconnects and updates status. Operations use the login account, or sudo if a sudo password is supplied. The account needs access to Docker.

Profile 默认为自动识别。管理员可选择 `jetson-thor`、`dgx-spark`、`jetson-orin`、`arm-cpu`、`amd-cpu`、`amd-cuda`、`arm-cuda` 或 `sophon-bm1688`，选择自动识别可清除覆盖。DGX Spark / GB10 单独识别为 `dgx-spark`，并兼容 `jetson-thor`。用 `GET /managed-nodes?profile=jetson-thor` 筛选时会返回两类节点，用 `profile=dgx-spark` 可只匹配 Spark。已授权应用可用自己的服务凭据读取脱敏清单。

The default profile is detected from the node. Administrators can override it with `jetson-thor`, `dgx-spark`, `jetson-orin`, `arm-cpu`, `amd-cpu`, `amd-cuda`, `arm-cuda`, or `sophon-bm1688`. Select Auto-detect to clear an override. DGX Spark / GB10 is identified as `dgx-spark` and also matches `jetson-thor`. Request `GET /managed-nodes?profile=jetson-thor` for both, or `profile=dgx-spark` for Spark matches only. Authorized applications can use their service credentials to read the public inventory.

**Check container runtime** pulls `SCHEDULER_NODE_TEST_IMAGE` (default `docker.io/library/busybox:1.37.0`), runs `/bin/true` in a temporary container, and removes the container. The image stays in the Docker cache. On restricted networks, configure a reachable image containing `/bin/true`. Model deployment and resource admission use their existing workflows.

| Method and v1 path | Access | Operation |
| --- | --- | --- |
| `GET /managed-nodes` | Signed-in VOS users and authorized applications / 已登录 VOS 用户及已授权应用 | Returns `items` and `can_manage`. The public projection includes `id`, `name`, `status` (`online` or `offline`), `arch`, `gpu_model`, `profile`, `detected_profile`, `compatible_profiles`, and `last_checked_at`. Administrators also receive connection settings, credential-presence flags, and hardware scan details. |
| `POST /managed-nodes` | Administrator / 管理员 | Verify and save an SSH node. Requires `name` and `host`. `ssh_port` defaults to 22 (1–65535), `ssh_user` defaults to `root`, and `auth_method` is `password` (default) or `key`. Supply `ssh_password` or `ssh_key` for the selected mode. Optional `sudo_password` enables sudo. |
| `PUT /managed-nodes/{id}` | Administrator / 管理员 | Update provided connection fields. If changing the authentication mode, supply its credential. Omit a credential to retain it. An empty `sudo_password` clears explicit sudo. |
| `POST /managed-nodes/{id}/rescan` | Administrator / 管理员 | Reconnect using saved credentials and refresh the hardware inventory. An SSH failure returns HTTP 502 with `NODE_SSH_FAILED` and preserves the last successful result. / 复用已保存的凭据刷新硬件清单。SSH 失败时返回 HTTP 502 和 `NODE_SSH_FAILED`，保留上一次成功的结果。 |
| `POST /managed-nodes/{id}/runtime` | Administrator / 管理员 | Pull the configured test image and run the temporary container. Returns `image`, `pulled`, and `started`. |
| `DELETE /managed-nodes/{id}` | Administrator / 管理员 | Remove the saved configuration. Returns `removed`. |

Use the VOS Bearer token and the same-origin base `/api/com.ictrek.v-scheduler/scheduler/api/v1`. Sending an SSH password, sudo password, or private key does not cause it to be returned in API responses. A connection, image pull, or container error is surfaced as an operation-specific error code. The test uses the fixed image setting and a fixed command.

用户通过 VOS 安装和管理本应用，无需 SSH 登录计算节点、下载程序或手工运行 Agent。本机采集组件随 App 自动运行；外部设备复用其所属 VOS 应用已有的管理能力。

## 在界面管理

1. 安装或升级 V-Scheduler 后，使用已有 VOS 管理员身份打开“节点管理”。不需要填写额外登录令牌。
2. 页面自动读取 VOS 原生集群成员与同机已安装 ModelInfer 的节点清单。两个来源分别显示状态；原生集群接口不可用时，ModelInfer 节点仍可显示。
3. ModelInfer 节点显示架构、GPU 型号、已有运行部署状态，以及其现有监控提供的 CPU、内存和 GPU 使用率。无需在计算节点额外部署采集程序。“打开 ModelInfer 管理”进入所属应用，继续使用该应用的节点与部署管理。
4. 点击节点的“预算规划”，保存显示名称、规划容量、常驻占用和系统保留。规划持久化在 Scheduler 自己的数据库中，使用版本号保护并发编辑；不更改 ModelInfer 部署，也不创建可执行 worker 或增加可预约资源。
5. 已由应用内部受控接入的节点可编辑批准预算、排空或恢复接收；执行器按批准模板定义，服务凭据按应用隔离，操作保留审计记录。仍有未确认停止的任务或许可时，拒绝修改、撤销或借此释放资源。

## 监控与控制边界

ModelInfer 接口由已安装应用的受信 VOS 地址与配置端口解析。只读取节点清单和 `GET /api/nodes/{id}/metrics`，不使用清单中的 SSH 地址，不复制 SSH 用户、密码、密钥、网络接口或错误原文。

指标仅保留数值与采样时间，去掉 Prometheus labels。超过 90 秒、非有限值、缺失的序列显示未知，不显示为零或空闲。Spark 等统一内存设备不会因为有 GPU 型号就被伪造为独立显存池；监控值也不自动成为调度预算。

现有 ModelInfer 远端管理与部署继续由其所属 VOS App 负责。当前未验证远端调度所需的完整执行、停止与故障恢复契约，所以这一路节点明确显示“调度控制待验证”，不会变为可调度。用户无需执行任何手工安装步骤。待管理链路具备条件后，由应用实现方验证并接入。

## 为后续 VOS App 管理适配器保留的接口

以下是应用开发接口，不是用户安装程序的流程：

| 接口 | 行为 |
|---|---|
| `GET /api/v1/nodes` | 合并本机、平台与应用发现的节点，包含来源新鲜度、脱敏指标和 `source_settings` |
| `POST /api/v1/node-sources/modelinfer/{id}` | 管理员保存规划：`version`、`display_name`、`capacities`、`resident_baseline`、`safety_reserve`；不会增加执行权限 |
| `POST /api/v1/node-sources/modelinfer/{id}/control` | 预留 `pause` / `resume` / `confirm-stopped` 控制契约；当前返回 HTTP 501、`VOS_NODE_CONTROL_PENDING_VERIFICATION`，不运行远端命令 |
| `GET /api/v1/management` | 管理员读取预算、执行器、服务身份元数据和操作记录，不返回令牌或哈希 |

规划接口使用乐观版本：首次创建 `version=0`，更新携带读取到的版本；冲突返回 409。未知来源 ID 返回 404。所有管理接口校验 VOS 管理员或内部管理员服务身份。

内部 worker 登记、单次邀请和执行器审批协议供 VOS App 自身的受控组件使用，不能要求最终用户在外部机器运行这些组件。本机仍使用随 App 安装的内置采集与执行服务。

## 多节点资源准入的实现范围

底层协议已支持固定 `model.infer` 模板：`node_id/resources` 表示主计算节点，`placements` 表示其余计算节点的独立预算。总计最多 32 个节点，不能重复主节点或其他节点。所有参与者须已通过受控应用接入并具有新鲜遥测；观察节点及预算规划不能作为可执行节点。

一次请求在同一事务中检查、预约全部参与节点。任一节点忙碌、排空或失联时整单拒绝；停止不明时保留全部预约。资源页逐节点记账，许可历史显示全部计算位置。模型分片、互联和部署生命周期继续由所属运行时负责。

这不表示 ModelInfer 发现的多机 vLLM 已接入调度。真实远端执行仍待 VOS App 管理适配器验证。异步多节点 gang 调度、任意远程 shell、文件复制、模型迁移和 HA 不在本版范围内。

公开字段见 [OpenAPI](../api/openapi-v1.json)，业务接入见 [接入标准](integration-standard.md)。

## 应用统一接入

「节点管理 → 应用统一接入」每 5 秒刷新已启用统一生命周期协议的应用、心跳、执行器批准预算、节点状态和未释放执行。可请求停止并卸载模型；界面保持“等待原生停止核验”，直到执行端回执通过后才移除。未接入的旧应用保留原自动绑定，不显示虚假的可停止状态。

节点约每 2 秒报告、超过 12 秒无心跳暂停新准入；应用心跳按响应间隔（当前 5 秒），20 秒过期暂停已登记执行器的新准入。两类心跳均不直接释放在途预约。接口、身份与完整停止示例见[统一接入指南](application-integration.md#unified-lifecycle)。

节点管理、执行资源和应用后端以扫描得到的主机名为主标题，并独立显示完整 IP 和 Profile。登记别名可在编辑节点时查看和修改。GET /managed-nodes 返回 hostname 与节点地址。

Node Management, Execution resources, and Application backends show the scanned hostname, full IP address and Profile. The registered alias is still editable. GET /managed-nodes returns the hostname and node address.

SSH 节点会在后台轮询复验已保存的连接。鉴权失败、sudo 权限不足、超时和无法连接分别显示，保留上次扫描的主机名和 Profile。VOS 登录失效时应用会尝试续期，并在当前页面重试读取。

The scheduler rechecks saved SSH connections in the background. It distinguishes rejected credentials, sudo authorization, timeouts, and unreachable hosts while preserving the last scanned hostname and profile. When a VOS session expires, the app attempts to renew it and retries reads on the current page.


<a id="monitoring-dependencies"></a>
## 节点监控依赖 / Monitoring dependencies

在「推理部署 → 节点监控」添加节点或点击「部署 / 重新部署」后，系统复用节点管理中保存的连接和权限：先使用节点已有镜像，缺失时自动下载到内置镜像中心，再分发并启动监控。计算节点无需访问外网。「部署进度」显示下载、分发和具体错误；恢复连接后在当前页面重新部署即可。首次下载需要主节点能访问镜像源，已有镜像可离线复用。

In Inference Deployments → Node Monitoring, adding a node or clicking Deploy / Redeploy uses the connection and permissions saved in Node Management. Existing node images are reused; missing dependencies are downloaded into the built-in image service, delivered to the node, and started automatically. Compute nodes need no Internet access. Deploy Progress shows download, delivery and concrete failures. Restore connectivity and redeploy on the same page. First downloads require upstream access from the primary; cached images can be reused offline.

主节点保存镜像中心已有的上游认证和代理配置，下载时复用这些配置。下载固定的监控镜像标签并保留全部平台，以支持主节点和计算节点架构不同。并发节点复用同一镜像下载；重新部署会接续仍在运行的下载任务。不会因重复部署强制重拉节点已缓存镜像。节点身份、SSH 密码/私钥、sudo 与本机执行权限仍由节点管理统一维护。

Downloads reuse the image service’s saved registry authentication and proxy configuration. Exact monitoring tags are downloaded for all platforms, supporting different primary/compute architectures. Concurrent nodes share a download; redeployment reuses a still-running transfer. Cached node images are not forcibly pulled again. Node identities, SSH passwords/keys, sudo and local execution permissions remain owned by Node Management.

监控依赖通过节点管理的镜像传输模块，经已登记的 SSH 或本机通道导入 Docker。目标节点只需 Docker，不要求安装 socat、skopeo 或配置不安全镜像仓库。主节点镜像仓库可保持回环监听，无需绑定宿主机 IP；API 路径、字段和权限不变。

Monitoring dependencies use Node Management’s image transfer module and the saved SSH or local channel to load Docker images. Target nodes only need Docker: socat, skopeo and insecure-registry configuration are unnecessary. The controller registry can keep its loopback binding without depending on a host IP. API paths, fields and permissions are unchanged.

Jetson 节点的 GPU 监控部署会自动使用节点已有的 NVIDIA 驱动库。已有部署报 20734 时，请在节点监控中点击「部署 / 重新部署」，并确认 GPU 指标可用。监控接口、字段和权限保持不变。

GPU monitoring on Jetson uses the node’s installed NVIDIA driver libraries automatically. If an existing deployment reports 20734, select Deploy / Redeploy in Node Monitoring and check that GPU metrics are available. The monitoring endpoints, fields and permissions are unchanged.

### API

监控接口与字段保持兼容：管理员使用现有 VOS Bearer 令牌，POST /inference/runtime/nodes/{id}/monitor/deploy 无请求体，GET /inference/runtime/nodes/{id}/monitor 查询组件和步骤。组件状态为 pending、deploying、deployed、failed；steps 的状态为 running、succeeded、failed。ensure-image 步骤现在包含自动下载进度，last_error 保留具体失败原因。

The monitoring API and fields remain compatible. Administrators use their existing VOS Bearer token: POST /inference/runtime/nodes/{id}/monitor/deploy has no request body; GET /inference/runtime/nodes/{id}/monitor returns components and steps. Component states are pending, deploying, deployed and failed; step states are running, succeeded and failed. The ensure-image step now includes automatic download progress, and last_error preserves the concrete cause.

- Base: `/api/com.ictrek.v-scheduler/scheduler/api/v1` under VOS; direct controller base `http://<host>:<controller-port>/api/v1` (default port 38120). HTTPS is provided by VOS. Header: `Authorization: Bearer <VOS administrator access token>`. Use the existing VOS login/iframe bridge; no separate node credentials are sent to monitoring APIs. JSON responses use `Content-Type: application/json`.
- `{id}` is the existing node ID returned by the node inventory, not a host address. POST has no query/body fields and returns the current snapshot after starting applicable workflows; HTTP success does not mean deployment is complete. Poll GET every three seconds until each component is `deployed` or `failed`. GET has no query/body fields. Responses can still contain the previous snapshot immediately after POST. Redeploy only once per attempt; POST has no idempotency key. There is no cancellation endpoint for the monitoring workflow.
- `{id}` 为节点清单的现有 ID，不是主机地址。POST 无查询参数或请求体，异步触发适用组件部署后返回当前快照；HTTP 成功不表示部署完成。每三秒轮询 GET，直到组件为 `deployed` 或 `failed`。刚触发时可能仍读到上次快照。每次重试只点一次，POST 无幂等键，监控工作流无取消接口。
- Response: The inference runtime envelope is `{code, category, data, msg, version}`; `data` is `{node_id: string, components: MonitorView[]}`. `code=0` means the API operation succeeded. Inspect component states for async errors. / 响应沿用推理运行时的 envelope，异步错误需检查组件状态。

| MonitorView field / 字段 | Type and meaning / 类型与含义 |
| --- | --- |
| `node_id`, `component`, `category` | Strings; node ID, `node-exporter` or `nvidia-gpu-exporter`, `system` or `gpu`. NVIDIA monitoring is included only for applicable hardware. / 节点 ID、组件类型与指标分类；GPU 组件按硬件适用性返回。 |
| `state` | `pending`: not started; `deploying`: working; `deployed`: verified; `failed`: retry after resolving error. / 未开始、部署中、验证成功、失败待重试。 |
| `service_id`, `service_name`, `image`, `workflow_id` | Strings; monitoring service identity, exact image and workflow ID; empty before available. / 服务标识、精确镜像和工作流 ID，尚未生成时为空字符串。 |
| `last_error` | String; empty without failure, otherwise concrete dynamic cause (including image-service code when available). / 无错误为空，否则为具体动态原因。 |
| `steps` | Array of `{name,title,state,detail,started_at,finished_at}`; empty before start. `name`: `prepare`, `ensure-image`, `deploy`, `register-consul`, `verify`, `finish`; `title/detail`: display text; `state`: `running`, `succeeded`, `failed`; timestamps strings; `finished_at` null while running. / 步骤数组，开始前为空；详情含下载和分发进度，未结束时间为 null。 |
| `deployed_at` | Nullable timestamp string, last successful deployment. / 上次部署成功时间。 |
| `created_at`, `updated_at` | Timestamp strings, empty for an unpersisted pending view. / 创建和更新时间，未持久化的待部署视图为空。 |

Preparation failures retain the existing codes: `20737` means the required image is still missing or automatic download is not configured; `20738` means upstream download, cancellation, timeout or node delivery failed; `20730` means registry lookup/address/reachability failed. An upstream download is bounded to 5 minutes per attempt with one retry; the monitoring waiter waits up to one hour and a retry resumes an existing active transfer. A transfer succeeding without a visible manifest is a failure, never a successful deployment. Generic VOS authentication/authorization failures remain HTTP 401/403; unknown node and workflow errors retain the runtime API's existing error envelope. No inference request routes, resource admission or execution permissions change.

准备失败保留原错误码：`20737` 为镜像仍缺失或自动下载未配置；`20738` 为下载、取消、超时或节点分发失败；`20730` 为镜像仓库查询、地址或连接失败。上游每次下载限时 5 分钟并重试一次，监控等待最多一小时，重新部署可接续已有任务。下载成功却查不到 manifest 仍算失败。VOS 鉴权失败保持 HTTP 401/403，未知节点和工作流异常沿用原运行时错误响应。推理请求路由、资源准入和执行权限不变。

```sh
curl -fsS -X POST "$BASE/inference/runtime/nodes/$NODE_ID/monitor/deploy" -H "Authorization: Bearer $VOS_TOKEN"
curl -fsS "$BASE/inference/runtime/nodes/$NODE_ID/monitor" -H "Authorization: Bearer $VOS_TOKEN"
```

### 统一节点接入 / Shared node access

节点管理保存节点身份、硬件 Profile、连接方式和凭据。应用后端部署（`/backend-deployments`）、远程 Ollama（`/ollama-nodes`）、权重传输及推理镜像操作复用内部 node-manager 接口；内置推理部署和监控工作流读取同一节点记录，通过 `nodes::ssh_target_of` 与 `SshExec` 复用 SSH / 本机执行、sudo 和宿主机权限检查。它们不要求用户在各功能重新填写连接信息。节点清单或监控在线不等于已获得推理资源准入，执行器心跳和批准预算仍分别校验。

Node Management owns identities, hardware profiles, connection modes and credentials. Application backend deployments (`/backend-deployments`), remote Ollama (`/ollama-nodes`), weight transfers and inference image operations reuse the internal node-manager API. Embedded inference and monitoring workflows read the same node records and use `nodes::ssh_target_of` and `SshExec` for SSH/local execution, sudo and host-access checks. Users do not enter separate connection details for each feature. Inventory visibility and healthy monitoring do not grant inference admission; executor heartbeats and approved budgets are checked separately.

内置的两个公共监控依赖在原站下载失败后，自动从内置镜像中心的镜像源目录选择前两个匹配源重试，目标镜像名保持不变。自定义镜像不会自动发往公共镜像源，用户取消下载后不再换源重试。

If the upstream fails, the two bundled public monitoring dependencies retry using the first two matching sources from the built-in image service’s mirror catalog, preserving the destination image name. Custom images are not sent to public mirrors. Explicit cancellation stops fallback attempts.

### 节点名称和首装镜像 / Node name and first deployment

添加节点时填写的名称用于节点列表、详情和推理部署选择。扫描得到的系统主机名单独显示，重新扫描不会替换节点名称。V-Scheduler 的节点管理和推理部署中的节点监控入口均在创建成功后启动适用的监控组件。查看节点的「部署进度」可以跟踪下载和分发，失败后可以在同页重新部署。

The name entered when adding the node appears in lists, details, and deployment selectors. The scanned system hostname is shown separately, and rescans preserve the name. Creating a node through either Scheduler Node Management or Inference Deployment starts the applicable monitoring workflows. Use Deploy Progress to follow download and delivery, and redeploy from the same page if needed.

如 Docker Hub 下载慢或不可达，在 VOS 应用设置中填写「节点监控 Docker Hub 加速源」并应用配置。填写可信镜像源域名（可带端口），例如 `docker.1panel.live`。两个内置监控依赖优先尝试该源，再尝试原站和已有候选源。仓库存入原镜像名。目标节点通过已登记连接接收镜像，不需要访问主节点的镜像仓库。

If Docker Hub is slow or unreachable, set **Node Monitoring Docker Hub Mirror** in the VOS app settings and apply the configuration. Enter a trusted hostname with optional port, for example `docker.1panel.live`. The two bundled monitoring images try that source first, then the upstream and built-in alternatives. The cache retains the original image name. The registered connection delivers images to the target node.

`POST /managed-nodes` saves the supplied `name` and asynchronously submits monitoring for the new node when embedded inference is enabled. Its response still describes the saved node. Read `GET /inference/runtime/nodes/{id}/monitor` for deployment status. The mirror is the VOS configuration `MODELINFER_MONITOR_DOCKER_MIRROR`, an optional string (empty by default) scoped to the two bundled dependencies.
