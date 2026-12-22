# 推理接管与集群节点 / Inference migration and cluster nodes

## 中文

管理员从 V-Scheduler 左侧导航打开「推理部署」，通过「部署列表」「模型卡片」「模型广场」「节点监控」「推理设置」切换。选择部署详情仍在当前工作区。存储集群的概览和成员由独立的 VOS 集群管理应用提供。推理部署继续使用原有运行时和迁移 API。SSH 算力节点与 VOS 集群成员按相同 IP 关联。集群成员状态用于显示来源，调度准入仍由节点授权、执行器与预算决定。列表暂时读取失败时会保留上次读取结果并停用操作。身份失效或权限撤销时会清空列表。

接管旧 ModelInfer 时，先记录部署和容器状态，备份 ModelInfer 数据库及 `/var/lib/modelinfer/plaza`。在 V-Scheduler 应用存储的 `inference/plaza` 下准备相同的卡片目录结构。模型权重继续使用已配置的模型仓库共享路径。

1. 在「节点管理 → 迁移 ModelInfer 部署」查看已有部署状态，或调用 `GET /inference/migration/preview` 核对源表和行数。
2. 等待启动或停止作业结束，在 VOS 停用旧 ModelInfer 管理 App，并核对现有推理容器与请求状态。
3. 单击「导入旧部署」，或调用 `POST /inference/migration/import`。服务确认旧 App 已停用、校验模型卡包摘要，并提交完整导入事务。报告冲突时，核对两侧已有记录后重试。源数据库保留。
4. V-Scheduler 检查导入回执和旧 App 状态后启动内置运行时。用 `GET /inference/runtime/health` 确认就绪，在「推理部署」核对记录、运行状态和真实推理请求。
5. 在内置服务开始修改部署前，可启用旧管理 App 恢复控制。V-Scheduler 检测到旧 App 再次接管后会退出内置管理进程。在两边发生配置或生命周期变更后，恢复前需按实际部署状态核对数据。

API 基址为 `/api/com.ictrek.v-scheduler/scheduler/api/v1`，管理接口使用管理员 Bearer 凭据。原生 ModelInfer 接口在 `/inference/runtime/` 下，Cluster Manager 原生接口在 `/cluster/runtime/` 下。例如读取推理部署用 `GET /inference/runtime/deployments`，查询集群状态用 `GET /cluster/runtime/cluster/status`。查看原生接口时同时检查 HTTP 状态和响应中的数字业务码。

预检和导入接口无需请求参数。预检返回 `source_present`、`tables` 和 `deployments_by_state`。`tables` 的值为非负行数，源表缺失时为 `null`。导入回执返回 `already_imported` 和 `tables`，其中只列出已导入的表。运行时开始接管后，后续导入会返回 `MODELINFER_IMPORT_RUNTIME_ENABLED`。如果提交后连接中断，先检查运行时健康接口和部署清单，再决定是否重试。

VOS 集群管理按需部署子项目。跨主机操作要求目标节点也运行 V-Scheduler 集群管理，并配置对应的受信 HTTPS 地址和独立管理员凭据。应用存储 `cluster/peers.json` 的键为节点 IP，每个值包含 `origin` 和 `token`。私有 CA 可放在同目录的 `peer-ca.pem`。限制凭据文件访问并在修改后重启控制器。

VOS 确认旧 ModelInfer 未安装或已卸载后，V-Scheduler 自动启动内置推理运行时。要保留旧版部署，请先停用旧应用并从「节点管理 → 迁移 ModelInfer 部署」完成导入。保留的停用安装也可由管理员显式开启接管。目标节点应已具备模型卡要求的镜像，缺少时仍可由原 Image Hub 分发。

### 推理镜像目录

打开「推理部署 → 推理镜像」读取人工维护的飞书 `infer_images`。A 列填写 `YYYYMMDD`，行序不限，第一行从 B 列开始填完整仓库名。每列取有有效标签的最新日期，保留该日期的每个不同标签，分别拼为 `repository:tag`。同名仓库列各自读取；内置 `ollama_server` 由应用发行流程管理。选择节点可看该机的镜像状态，绿色「已准备」表示 Docker 可检查镜像且平台相符。它不代表模型已运行。

VOS 管理员可选择目标节点和「拉取镜像」。进度会自动更新。中断后点「继续拉取」，Docker 会复用可用镜像层，经 SSH 中继的归档会从目标文件长度继续，并在导入前校验 SHA-256。归档失败的续传数据可保留至次日，已经完成的 Docker 层由节点镜像存储管理。若镜像需修复，点「重新拉取」，确认后删除该标签并重新准备。也可单独删除所选节点的标签。存在引用该镜像的容器时，这两个动作会失败。新安装默认启用「ModelInfer 本机免密访问」，「ModelInfer 宿主机 PID 模式」默认为 `host`。控制器以特权模式运行。升级时请核对旧配置。管理员在「推理部署 → 推理镜像」选择「主节点（本机）」即可拉取。无需本机访问时关闭该选项并清空 PID 模式。API 路径和鉴权不变。

正式镜像提供飞书只读配置，打开或刷新页面时会实时读取目录。已有应用私有只读配置继续优先使用。

使用 VOS Bearer Token 调用控制器 `GET /inference/images/catalog` 获取 `items` 和 `can_manage`。每项返回 `column`、`repository`、`tag`、`image_ref` 和 `date`。管理员对本机使用 ID `primary`，对远端使用 `GET /managed-nodes` 返回的节点 ID，再调用 `POST /inference/images/nodes/{id}`，JSON 字段 `action` 取 `status`（最多 64 个引用）、`pull`、`repair` 或 `remove`（后三种只接收一个最新目录引用），`images` 为引用数组。轮询 `status` 到终态。旧版目录与 Profile 登记 API 仍可供既有客户端访问。详见应用内「API 文档 → 调度管理 API」中的请求示例和状态。

本机权限关闭时节点镜像 API 返回 HTTP 409 和 `INFERENCE_PRIMARY_HOST_ACCESS_DISABLED`。

### Inference image catalog

Open **Inference deployments → Inference images** to read the manually maintained Feishu `infer_images` tab. Column A contains `YYYYMMDD` dates in any order. Row 1 contains full repositories starting in column B. Each column selects its latest date with a valid tag. Each distinct tag on that date becomes a `repository:tag`. Matching repository names may have separate columns for different models. The app release supplies the bundled `ollama_server`. Select a node to see its status. A green **Ready** means Docker can inspect the image and its platform matches the target.

A VOS administrator can select a node and **Pull image**. The page polls while work is active. **Resume pull** reuses available Docker layers. An SSH relay resumes at the stored target archive offset and verifies the archive SHA-256 before importing it. Failed archive transfers can retain staging into the next day. **Pull again** removes the tag and prepares it again. **Remove image** deletes only the selected node's tag. Both actions reject images referenced by a container. New installations enable ModelInfer local host access and set ModelInfer host PID mode to `host` by default. The controller runs in privileged mode. Check saved settings during upgrades. Administrators can select the primary node under Inference deployments → Inference images and pull an image. To opt out, disable local host access and clear PID mode. API routes and authentication are unchanged.

Release images provide the read-only Feishu configuration. Opening the page or clicking Refresh reads the current catalog. An existing app-private read-only configuration takes precedence.

Local image operations return HTTP 409 with `INFERENCE_PRIMARY_HOST_ACCESS_DISABLED` when host access is disabled.

Use a VOS Bearer token with controller `GET /inference/images/catalog` to read `items` and `can_manage`. Entries include `column`, `repository`, `tag`, `image_ref` and `date`. Administrators use `primary` for the local host or the ID from `GET /managed-nodes` for a remote node with `POST /inference/images/nodes/{id}`. Send `action` as `status` (up to 64 references), `pull`, `repair` or `remove` (one current reference for each of the latter three). Send references in the `images` array. Poll `status` for operation receipts. Legacy image and Profile registration APIs remain available to existing clients. See **API Documentation → Scheduler management API** for the payload and state reference.

### 查看节点实际资源 / View live node resources

管理员打开「资源与任务 → 执行资源」可查看仅观察节点的逻辑 CPU 数与利用率、系统内存已用／总量／可用、GPU 利用率，以及采样时间。内置推理和 SSH 节点管理启用后，采集使用节点保存的 SSH 连接。Jetson 或 GB10 的 GPU 与 CPU 共享系统内存，页面只计算一次。支持采集的独显会另外显示显存。缺失或超过 90 秒的采样显示为不可用。检查 SSH 连接配置后等待下一次采集。硬件空闲量与调度批准预算各自显示。

Administrators can open **Resources and tasks → Execution resources** for the logical CPU count and utilization, system memory used, total and available, GPU utilization, and sample timestamp on observation-only nodes. Enable the embedded inference runtime and SSH node management so the controller can sample through the node’s saved connection. Jetson and GB10 report shared system memory once. Discrete GPUs with supported telemetry show their own device memory. Missing or stale samples (90 seconds) are shown as unavailable. Verify the saved SSH connection and wait for the next sample. Scheduling budgets are displayed independently of hardware availability.

`GET /nodes` uses the existing scheduling API administrator Bearer token and takes no parameters. See **API Documentation → Scheduling API → Nodes and placements** for the response fields and errors. Read live samples from `data[].modelinfer_source.node.host_resources` when `modelinfer_source.fresh` is true. The SSH sample object can be absent when the connection or probe fails. GPU fields can be null for unsupported devices.

## ModelInfer 本机节点、部署文件和电源 / Local nodes, deployment files and power

打开「节点管理 → 节点概览」查看主节点和 SSH 节点。绿色表示在线，橙色表示准备或电源操作进行中，红色表示离线或关机。管理员可在推理运行时就绪时对在线节点执行关机或重启，确认前请核对节点名称和地址。主节点关机会中断调度。有任务时先停止任务，不会自动强制关机。展开「更多」查看权重来源、编辑连接、验证容器运行或移除 SSH 节点。未绑定 SSH 的成员默认折叠。审批和事件在「节点与权限」，应用授权在「应用统一接入」。沿用现有节点查询和电源 API。

Open Node Management → Node overview to see the primary and SSH nodes. Green indicates online, amber indicates preparation or a power operation, and red indicates offline or powered off. Administrators can shut down or restart online nodes when the inference runtime is ready. Check the name and address before confirming. Shutting down the primary interrupts scheduling. Stop active work first. The overview never forces shutdown. Expand More for the weight source, connection settings, container checks or removal. Unbound members are collapsed by default. Use Nodes and permissions for approvals and events, and Application integration for application access. Node and power APIs are unchanged.

在「推理部署 → 节点监控」查看列表或节点详情。绿色表示已开机且在线，橙色表示正在检测连接、关机或重启，红色表示离线或已关机。离线也可能是网络中断。只有在线节点可点「关机」或「重启」。指令下发后等待下一次连接检测，恢复网络或开机后可点「测试连接」更新状态。颜色和按钮限制仅用于界面，节点查询和电源 API 不变。

Open Inference Deployments → Node Monitoring and check the list or node details. Green means online. Amber indicates a connection check, shutdown or restart in progress. Red means offline or powered off. Network loss can also cause an offline status. Shut down and Restart are available only for online nodes. After sending a command, wait for the next connectivity check. After restoring connectivity or power, click Test connection to refresh the status. These indicators and button restrictions apply only to the UI. The node and power APIs are unchanged.


「节点监控」「创建部署」和「推理镜像」均显示主节点。VOS 已授予宿主机执行权限时，Scheduler 启动后扫描并登记本机，已有本机登记继续使用。权限关闭或扫描尚未成功时，页面显示当前状态，此时无法执行本机 Docker 操作。

Node monitoring, new deployments, and inference images all display the primary node. When VOS grants host execution, Scheduler discovers and registers the host at startup and reuses an existing local record. Until host execution and discovery are available, the interface explains why local Docker operations are unavailable.

The authenticated Scheduler `GET /managed-nodes` and administrator `GET /inference/runtime/nodes` expose `primary_host_access` (boolean) and `primary_node_id` (the saved ModelInfer node ID, or null before registration). An administrator can use that ID in the existing deployment and inference-image APIs. The administrator `GET /nodes` includes `primary: true` on the embedded local Agent. The Agent ID and ModelInfer ID are used by their respective APIs.

已登录用户从 Scheduler `GET /managed-nodes` 查询主节点，管理员也可调用 `GET /inference/runtime/nodes`。响应中的 `primary_host_access` 为布尔值，`primary_node_id` 是登记后的 ModelInfer 节点 ID，未登记时为 null。管理员可在现有推理部署及镜像 API 使用该 ID。管理员调用 `GET /nodes` 时，内置本机 Agent 行返回 `primary: true`。Agent ID 和 ModelInfer ID 分别用于各自的 API。

节点监控使用 `GET /inference/runtime/nodes?include_primary=true`。主节点参加搜索、状态筛选、计数和分页，匹配时排在首行。未登记时返回只读展示行，`id` 为 `@primary`、`access_mode` 为 `local`、`status` 为 `unavailable`，且 `primary_node_id` 为 null。调用方可用 `status=unavailable` 筛选此行。省略 `include_primary` 或传 false 时返回原有登记节点列表。

Node monitoring uses `GET /inference/runtime/nodes?include_primary=true`. The primary is counted, searchable, filterable and paginated. It appears first when it matches the current filters. Before registration, the display-only row has `id: @primary`, `access_mode: local` and `status: unavailable`, with `primary_node_id: null`. Use `status=unavailable` to filter for this row. Omit `include_primary` or pass false to get the existing registered-node list.

自动发现需要在 VOS 应用配置中启用 `SCHEDULER_MODELINFER_HOST_ACCESS` 并将 `SCHEDULER_MODELINFER_PID_MODE` 设为 `host`。默认使用隔离的 PID 命名空间。启用后容器以特权模式访问当前宿主机，适用于由设备管理员维护的主机。自动扫描填写硬件信息。本机就绪后可用于推理运行配置。分节点继续使用 SSH。

在「推理部署 → 部署列表」打开运行配置的文件覆盖。选择模型卡中的脚本，编辑并保存，下一次启动部署会使用修改后的文件。删掉覆盖可在下次启动恢复卡片默认文件。模型卡原件由模型广场管理。节点列表和详情支持关机及重启，繁忙节点默认拒绝，确认采用强制模式会跳过任务和占用检查。接口成功表示命令已下发。

Automatic discovery requires enabling `SCHEDULER_MODELINFER_HOST_ACCESS` and set `SCHEDULER_MODELINFER_PID_MODE` to `host`. The default keeps the PID namespace isolated. The two settings allow privileged access to the current host and are intended for device administrators. Discovery fills in the hardware details. The local node is available to ModelInfer deployments once it is ready. Remote nodes use SSH.

Open a deployment's file overrides from **Inference deployments → Deployments**. Select a script from the model card and save an override to use it on the next deployment start. Removing the override restores the card's default on the next start. The node list and details provide shutdown and reboot. Requests are blocked when the node has active work. Explicit force skips both Scheduler and ModelInfer occupancy checks. A successful response confirms command dispatch.

API base: `/api/com.ictrek.v-scheduler/scheduler/api/v1/inference/runtime`. Use an administrator VOS bearer token. Direct controller access uses `http://<vos-host>:38120/api/v1/inference/runtime` by default. The native operations use the existing numeric ModelInfer envelope. An API client checks both HTTP status and the envelope `code` (0 means success). / 使用 VOS 管理员 Bearer。调用同时检查 HTTP 状态和 ModelInfer 响应的数字 `code`（0 为成功）。

| Method and path | Contract / 契约 |
| --- | --- |
| `GET /nodes/local-info` | Probe the current host without saving a node. Requires local host access. / 扫描本机并返回硬件信息。需启用本机免密访问。 |
| `POST /nodes` | Existing node fields apply. Set optional `access_mode` to `local` for the current host (SSH credentials are ignored) or leave it at the default `ssh` for remote nodes. / 沿用节点字段。指定 `local` 时忽略 SSH 凭据，默认 `ssh`。 |
| `POST /nodes/{id}/power` | JSON `{"action":"reboot","force":false}`. `action` is required and accepts `reboot` or `shutdown`. Optional boolean `force` defaults to false. Success returns `node_id`, `action`, `force` and ISO-8601 `accepted_at`. Scheduler returns HTTP 409 `NODE_HAS_SCHEDULER_WORK` for pending or active work. Native codes `20756` and `20757` indicate an occupied node and a failed command. / 可选 `force` 默认 false。409 表示有调度任务，20756 表示运行配置占用，20757 表示下发失败。 |
| `GET /deployments/{id}/file-overrides` | Returns `files` (each has `path`, `size_bytes`, `override_id` and nullable `updated_at`), plus `overridden`, `max_content_bytes` and `max_files`. / 查看文件和覆盖数量与限制。 |
| `GET /deployments/{id}/card-files/content?path=<relative-script>` | Read the original model card script. / 读取原始脚本。 |
| `POST /deployments/{id}/file-overrides` | JSON with required script `path` and optional `content`. Omitted or null content copies the original. / 提交路径和可选内容，未指定内容时复制原文。 |
| `GET /deployments/{id}/file-overrides/{override_id}` | Returns `id`, `deployment_id`, `path`, `content`, `original_content`, `size_bytes`, `created_at` and `updated_at`. Create and update return the same shape. / 读取覆盖详情。创建和更新返回相同字段。 |
| `PUT /deployments/{id}/file-overrides/{override_id}` | JSON with string `content`; replace a script override. / 替换覆盖内容。 |
| `DELETE /deployments/{id}/file-overrides/{override_id}` | Clear the deployment override. / 删除覆盖。 |

Overrides accept up to 64 script files per deployment and 1 MiB of UTF-8 content per file. Use a script path from the file list. Native `20753` means local host execution is unavailable, `20754` means the override input is invalid and `20755` means the model-card file or override was not found. / 每个部署最多覆盖 64 个文件，每个文件最多 1 MiB。使用文件清单里的路径。20753 表示本机执行不可用，20754 表示覆盖输入无效，20755 表示脚本或覆盖不存在。
