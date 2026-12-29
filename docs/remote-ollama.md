# 分节点后端 / Remote Node Backends

## 部署和调用

1. 在「节点管理 → 节点与权限 → SSH 算力节点」登记有 Docker 的节点，并指定硬件 Profile。在「节点管理 → 分节点后端」选择节点，点击「部署分节点后端」。独立部署创建权重管理和 Ollama 两个容器，使用专用 Docker 卷和端口，目标只需 SSH 和 Docker。同一部署已经运行时直接使用其节点后端。目标上的 VOS V-Scheduler 继续独立运行，界面仍可查看和撤销旧版接入记录。节点标签横向排列。点击可展开节点详情，再点一次收起。展开后查看部署阶段、权重任务与实际运行状态。

分节点部署自动准备镜像，完成后显示「就绪」。在镜像准备前核对目标主机和设备 Profile。轮询部署记录时，`last_error` 可返回 `OLLAMA_NODE_TARGET_IS_LOCAL`（改选其他节点）、`OLLAMA_NODE_PROFILE_MISMATCH`（核对节点设置）、`OLLAMA_NODE_IDENTITY_CHECK_FAILED`（检查 SSH）或 `OLLAMA_NODE_START_FAILED`（检查容器运行时）。

Deployment prepares its images automatically and shows Ready after completion. Before pulling images, it verifies the target host and device Profile. Poll `last_error` for `OLLAMA_NODE_TARGET_IS_LOCAL` (select a different node), `OLLAMA_NODE_PROFILE_MISMATCH` (check node settings), `OLLAMA_NODE_IDENTITY_CHECK_FAILED` (check SSH), or `OLLAMA_NODE_START_FAILED` (check the container runtime).

节点无法连接时显示「不可用」。选择主节点 NFS 后，分节点卡片只显示共享权重与运行模型，隐藏目标 Model Hub 的下载、任务和本地权重操作。已有部署的设置与挂载不一致时，在「分节点后端」点击「应用权重方式」并等待结果。切换要求节点没有活动任务，保留远端权重。旧接入切换至独立后端时保留目标 VOS 的原有服务。应用操作使用现有部署、撤销和状态查询 API，轮询字段 `placement`、`nfs_available` 和 `last_error` 保持兼容。

The UI shows Unavailable when a node cannot be reached. Selecting primary NFS shows shared weights and running models and hides target Model Hub downloads, jobs, and local weight controls. When a deployment's mount differs from its saved setting, select **Apply weight mode** in Remote Node Backends and wait for the result. The node must be idle. The operation preserves remote weights and leaves the target VOS services running when converting a legacy attachment. The UI uses the existing deployment, removal, and status APIs. The polling contract retains `placement`, `nfs_available`, and `last_error`.

2. 在分节点的「准备模型权重」选择来源 `ollama`、`hf` 或 `ms`。目标节点直接下载支持 Ollama 模型名或 HF/MS 的 `org/repo`。只读 NFS 从已挂载的主 Model Hub 读取，SSH 从主节点的 Model Hub 复制并验证 SHA-256。NFS 共享未就绪时可选择 SSH 或在目标节点下载。已有 VOS 实例使用其自己的 Model Hub。
3. 等待任务完成。对 Ollama 权重选择对话、向量或重排并启动模型。HF/MS 文件可由目标节点上的兼容推理服务使用。Ollama 启动需要已导入的 Ollama 模型名。按模型实际能力选择服务。
4. 在「模型与上游」按目标节点名称找到模型。复制「调用方式」的地址与完整模型 ID。使用管理员签发的模型访问 Key 或有权限的 VOS 用户令牌。启动分节点 Ollama 模型后，主节点会自动按目标节点容量和权重大小登记资源预算。模型保持加载、权重标识匹配、目标节点调度心跳正常且绑定就绪后，才会出现在可调用目录和 Auto 候选中。停止模型或节点心跳中断后会自动撤出。
5. 更新或删除权重前停止该模型并等待任务完成。使用「更新权重」重新执行当前权重来源的准备方式。点击「撤销部署」移除本机创建的容器，默认保留私有权重卷。明确选中清理才删除该卷。接入已有 VOS 实例时，撤销只清除主节点的接入记录。

新部署固定监听目标节点的回环端口。权重管理使用 `43005`，三个 Ollama 分别使用 `43034`、`43134`、`43234`。主节点经已登记的 SSH 通道连接。其他应用统一通过主节点的网关和模型访问 Key 调用。

若节点无法访问 Hugging Face 官方源，可在主 V-Scheduler 安装配置启用 `HF_MIRROR_ENABLED` 并设置 `HF_ENDPOINT`。新部署的下载服务采用同一镜像地址。应用配置变更后，撤销再部署可保留私有权重，并让新的下载服务读取设置。主节点的下载凭据仅保存在主节点。

## Deploy and invoke

1. Register a Docker-capable target with a fixed hardware Profile under **Node Management → Nodes and permissions → SSH compute nodes**. Under **Remote Node Backends**, select **Deploy node backend**. Standalone deployment creates the Model Hub and Ollama containers with dedicated ports and a Docker volume. The target needs SSH and Docker. The same deployment is reused if it is already running. A VOS V-Scheduler installed on the target runs independently. The interface can still show and remove legacy attachments. Select a node tab to expand its deployment, weights and runtime details. Select it again to collapse.
2. Select `ollama`, `hf` or `ms` in **Prepare model weights**. Use an Ollama model name or a Hugging Face or ModelScope `org/repo`. Direct downloads run on the target node. Read-only NFS reads verified files from the primary Model Hub share. SSH copies selected files from the primary hub and verifies SHA-256. If the share is unavailable, choose SSH or direct download. An attached VOS instance uses its existing Model Hub.
3. After preparation, start a compatible Ollama model on chat, embedding or rerank. HF/MS files are available to compatible runtimes on the target. Ollama expects an imported Ollama model name.
4. Under **Models & upstreams**, find the target by name and open its invocation examples. Use the qualified model ID and a scoped model access key or an authorized VOS user token. After starting an Ollama model on a remote node, the primary registers a resource budget using the target capacity and model weight size. The callable catalog and Auto candidates require the model to be loaded, its weight digest to match, the target node to have a current scheduler heartbeat, and the binding to be ready. Stopping the model or losing the node heartbeat withdraws it automatically.
5. Stop the target model and wait for its work to finish before updating or deleting weights. **Update weights** follows the model's current preparation method. Removing a managed deployment stops its containers and retains its private weights by default. Explicit cleanup deletes the deployment's private volume. Detaching an existing VOS instance removes the primary controller's association.

New deployments listen on fixed target loopback ports. Weight management uses `43005`. The three Ollama roles use `43034`, `43134` and `43234`. The primary reaches them over the registered SSH connection. Application clients use the primary gateway and model access keys.

If the target cannot reach Hugging Face, enable `HF_MIRROR_ENABLED` and set `HF_ENDPOINT` in the primary VOS app configuration. New target download services use the same mirror address. Remove and redeploy the group with its private volume retained to apply a change. Download credentials remain on the primary.

## 服务部署与 API 兼容 / Service deployment and API compatibility

[独立节点的权重卷、NFS 挂载点和应用复用路径 / Standalone node volumes, NFS mount points and application reuse](model-weight-transfer.md#宿主机挂载--host-mounts)

主节点 NFS 挂载可用时，「节点权重」和 `GET /ollama-nodes/{id}/models` 会列出共享中可访问的就绪模型。本节点已有记录优先，同 ID 只显示一项。直接共享的记录带 `weight_transport: "nfs"` 和 `shared_read_only: true`，HF 和 ModelScope 可用 `/models/files` 读取文件清单。启动共享的 Ollama 模型时，节点后端自动校验并建立本地索引，权重仍从 NFS 读取。共享源文件应在主节点管理。

With the primary NFS mount available, **Node weights** and `GET /ollama-nodes/{id}/models` include accessible, ready models on the share. An existing local record takes precedence for the same ID. Directly shared entries carry `weight_transport: "nfs"` and `shared_read_only: true`. Use `/models/files` to inspect HF and ModelScope files. Starting a shared Ollama model verifies its weights and creates the local index automatically. Weight reads still go to NFS. Manage shared source files on the primary.

主节点运行 controller、独立节点后端及一个 Ollama 容器。分节点一键部署节点后端和 Ollama 两个容器。Ollama 容器内保留对话、向量和重排三个进程。主节点承担 PGV、调度、准入和 Key。Model Hub 在两种部署中使用同一启动入口，分节点上的 Ollama 默认空闲启动。已部署的旧四容器组可继续使用。需要切换时，在无运行任务时删除该部署并保留权重，再按同一节点重新部署。接入同 Profile 的现有服务组后可从主节点管理其模型，撤销接入时保留该组。

The primary runs three containers: controller, independent node backend and Ollama. A remote deployment starts the node backend and Ollama containers. The Ollama container starts separate chat, embedding and rerank processes with no models preloaded. PGV, scheduling, admission and API keys stay on the primary. Both roles use the same Model Hub startup. Existing four-container groups remain usable. To switch layouts, remove the idle deployment while retaining its weights, then deploy it again on that node. An attached group keeps its services when detached.

现有应用继续使用原 Model Hub 和网关地址。推荐新接入从容器网络使用 `http://v-scheduler-node-backend:6005`，同域或宿主客户端沿用现有入口。详情参见 [Model Hub API 兼容和迁移](model-management.md)。

分节点部署、探测和撤销脚本经托管 SSH 的标准输入交给 `/bin/sh` 执行。节点可使用自己的默认登录 Shell。

Deploy, inspect and removal scripts use `/bin/sh` over managed SSH stdin. Nodes can keep their usual login shell.

Existing clients can keep their Model Hub and gateway URLs. New container clients can use `http://v-scheduler-node-backend:6005`. See [Model Hub API compatibility and migration](model-management.md).

权重管理使用 SSH 上已授权的固定操作，推理入口仍要求目标允许转发到对应的 Ollama 回环端口。可读取权重时，推理仍可能不可达。需调用分节点推理时，在目标 SSH 策略中开放该实例的对应推理端口，再从主网关验证。

Weight management uses fixed operations over the authorized SSH connection. Inference requires SSH forwarding to the matching Ollama loopback ports. If weights are readable but inference is unavailable, check the target’s forwarding policy for those ports and verify through the primary gateway.

## 管理接口 / Management API

Use the VOS same-origin base `/api/com.ictrek.v-scheduler/scheduler/api/v1` or `http://v-scheduler:38120/api/v1` from an application container. Send a VOS administrator Bearer token. JSON mutations use `Content-Type: application/json`. In the app open **API Documentation → Scheduling Management API → Remote Node Backends** for types, responses and errors.

以下路径以调度管理 API 为基址，使用 VOS 管理员 Bearer 令牌。成功响应为 `code=OK` 和 `data`。应用内「API 文档 → 调度管理 API → 分节点后端」列出字段、响应和错误。

| HTTP | Path | Data / 用法 |
| --- | --- | --- |
| GET | `/ollama-nodes` | Up to 200 groups in `data.items` / 最多 200 条部署 |
| PUT, GET, DELETE | `/ollama-nodes/{id}` | PUT accepts optional `mode=managed|existing`. An omitted mode defaults to standalone on first deployment and keeps the current mode on retry. Switching an existing deployment requires removal first (409 `OLLAMA_NODE_MODE_CONFLICT`). DELETE accepts optional `delete_weights` (default false) / 首次部署默认独立，重试沿用已有方式。切换须先撤销。默认保留权重 |
| GET, DELETE | `/ollama-nodes/{id}/models` | GET accepts `status` (`ready` by default, `all`, `pulling`, `failed`, `deleting`). DELETE requires `model_id` / 列出或按 ID 删除权重 |
| GET | `/ollama-nodes/{id}/models/files?model_id=…` | List HF/MS files / 列出节点仓库文件 |
| POST | `/ollama-nodes/{id}/models/update?model_id=…` | Update a direct-download model / 从目标节点更新直接下载的模型 |
| POST | `/ollama-nodes/{id}/models/check-update?model_id=…` | Compare with the repository / 检查上游版本 |
| GET, POST | `/ollama-nodes/{id}/downloads` | List downloads or submit `source`, `model_id`, and optional `files`, `append`, `force` as in Model Hub / 直接下载与任务列表 |
| GET | `/ollama-nodes/{id}/downloads/{task_id}` | Inspect a native Model Hub download / 查看下载阶段 |
| GET, POST | `/ollama-nodes/{id}/transfers` | Inspect or submit `method` (`download`, `nfs` or `ssh`), `source` (`hf`, `ms`, `ollama`), and `model_id` / 查询或提交权重传输 |
| POST | `/ollama-nodes/{id}/transfers/{job_id}/retry` | Retry the same failed preparation / 续传同一失败任务 |
| GET | `/ollama-nodes/{id}/runtime` | `data.runtimes` contains runtime state and `gateway_reachable` for each role. False includes pending discovery / 查看各角色运行模型与主网关连通状态，探测未完成也为 false |
| POST | `/ollama-nodes/{id}/runtime/{role}/{action}` | `qa`, `embedding`, `rerank` and `start` or `stop`. Body contains `model`. When starting, optional `keep_alive` controls residency. Check `confirmed` / 指定角色和模型启停，检查确认回执 |

Deployments report `pending`, `ready`, `failed`, `removing`, `removed` or `remove_failed`. The list hides removed deployments. The new worker uses `placement=managed`. Attached instances use `placement=existing`. `placement=null` means placement is still unresolved. Check `last_error` when a deployment fails or a previously ready node becomes unreachable.

部署记录包含 `pending`、`ready`、`failed`、`removing`、`removed`、`remove_failed`。列表隐藏已撤销记录。新部署为 `placement=managed`，已有实例为 `existing`，尚未确定为 `null`。部署失败或节点失联时查看 `last_error`。

部署中使用 `GET /ollama-nodes` 或 `GET /ollama-nodes/{id}` 读取可选的 `deployment_progress`。从 `queued`（等待）到 `checking`（检查目标），随后 `waiting_image`（等待准备槽）、`scheduler_image`（节点后端镜像）、`ollama_image`（Ollama 镜像）、`starting`（启动）、`verifying`（核验）。`images_ready` 与 `images_total` 分别表示已就绪镜像数量及总数（2）。`image_step` 可能是 `pulling`（目标拉取）、`staging`（主节点准备镜像包）、`sending`（送入 SSH）、`importing`（等待目标导入），不适用时为 null。`bytes_processed` 是已经写入归档或送入 SSH 的字节数，`bytes_total` 是镜像包大小。无法观测时返回 null，且发送完成仍需等待目标确认导入。

While pending, `GET /ollama-nodes` and `GET /ollama-nodes/{id}` include optional `deployment_progress`. Phases are `queued`, `checking`, `waiting_image`, `scheduler_image`, `ollama_image`, `starting`, and `verifying`. `images_ready` is the number of completed images out of `images_total` (2). The current `image_step` is null, `pulling` on the target, `staging` the archive on the primary, `sending` it over SSH, or `importing` on the target. `bytes_processed` counts archive bytes written or bytes sent into SSH. `bytes_total` is the completed archive size. Unknown byte fields are null. Target import must still complete after SSH sending.

Download phases follow Model Hub `PENDING`, `DOWNLOADING`, `VERIFYING`, `READY`, `FAILED` and `error_msg`. Cross-node transfers report `queued`, `running`, `succeeded` or `failed`, with bytes and a failure code. NFS can leave `bytes_total` null. Retry the same source, model and method after an SSH interruption to resume confirmed offsets. Prepare a shared snapshot again after the primary updates it. The API runs one transfer at a time per node.

直接下载沿用 Model Hub 阶段 `PENDING`、`DOWNLOADING`、`VERIFYING`、`READY`、`FAILED` 和 `error_msg`。跨节点传输返回 `queued`、`running`、`succeeded`、`failed`、字节数和失败码。NFS 的 `bytes_total` 可以为 `null`。SSH 中断后以相同参数重试可继续已确认分块。共享文件更新后重新选择该模型准备。每个节点同时处理一个传输。

For HTTP 401 or 403, renew the VOS identity or check administrator access. For HTTP 409, check task state, model activity and whether the attachment supports cleanup or transfer. For HTTP 503, verify SSH, target Profile, Docker and image prerequisites. Check `OLLAMA_NODE_PORT_IN_USE` for a fixed port conflict and `OLLAMA_NODE_NFS_UNAVAILABLE` for an unmounted share.

HTTP 401 或 403 时检查 VOS 登录与管理员权限。HTTP 409 时查看该节点的任务、模型活动和支持的部署操作。HTTP 503 时检查 SSH、目标 Profile、Docker 和已发布镜像。`OLLAMA_NODE_PORT_IN_USE` 表示固定端口被占用。`OLLAMA_NODE_NFS_UNAVAILABLE` 表示共享尚不可用。

## 调用示例 / Invocation example

Use `GET /v1/models` or **Models & upstreams** to obtain the qualified ID. The route for chat is `/v1/chat/completions`, for embeddings `/v1/embeddings`, and for rerank `/v1/rerank`. The prefix `ollama-node-{id}-{role}/` selects a specific node and role. The remote native services are private transport endpoints. An access key authenticates a request. The primary binds the exact target before exposing a remote model. During the discovery interval, a model withdrawn after it stops is absent from the callable catalog. A request that reaches admission after the model has unloaded returns HTTP 503 with `MODEL_BINDING_PENDING`. Start the model again and refresh the catalog. Remote calls use the target runtime options and keep-alive. Custom `options` or `keep_alive` return HTTP 422. Requests may specify one output token limit up to 131,072 and `n=1` when supported by the selected endpoint. See [the gateway API reference](api-reference.md) for model routing.

在「模型与上游」打开对应节点模型的「模型访问 Key」。开发者也可以用管理员的 VOS 用户令牌向主网关发送 `PUT /api/v1/models/access-key`。JSON 中 `upstream_id` 填 `ollama-node-{id}-{role}`，`model` 填目录中的模型 ID，`access_key` 传 `true` 生成、传 16–512 个可见 ASCII 字符设置已有 Key，或传 `null` 撤销。生成的明文只在响应中的 `model_access_keys[].api_key` 返回一次。模型 Key 用于推理与模型发现。停止后目录会随探测撤出该模型。若请求准入时目标已卸载，API 返回 HTTP 503 和 `MODEL_BINDING_PENDING`。请在指定节点重新启动模型，并刷新目录。远程调用使用目标节点的运行参数和驻留设置，传入自定义 `options` 或 `keep_alive` 返回 HTTP 422。可在所选接口支持时指定一个输出上限，最高 131,072 token，且 `n` 只接受 1。下载、传输、部署和启停使用 VOS 管理员令牌。

An administrator can use **Model access key** on a node model, or send `PUT /api/v1/models/access-key` to the primary gateway using a VOS administrator user token. Send JSON with `upstream_id` set to `ollama-node-{id}-{role}`, `model` set to the model ID, and `access_key` set to `true` to generate a key, 16–512 visible ASCII characters to set an existing key, or `null` to revoke it. Generated plaintext appears once in `model_access_keys[].api_key`. Model keys authorize inference and model discovery. Download, transfer, deployment and runtime operations use an administrator token.

```sh
BASE=http://v-scheduler:8080
curl -fsS "$BASE/v1/chat/completions" \
  -H "Authorization: Bearer $MODEL_KEY" \
  -H 'Content-Type: application/json' \
  -d '{"model":"ollama-node-NODE_ID-qa/smollm2:135m","messages":[{"role":"user","content":"Hello"}]}'
```


### 统一准备和续传 / Unified preparation and resume

管理员在「分节点后端 → 准备模型权重」选择来源 `hf`、`ms` 或 `ollama`，填写模型 ID，并选择目标下载、NFS 或 SSH。通过 `POST /ollama-nodes/{id}/transfers` 提交 `{"source":"hf","model_id":"org/repo","method":"download"}`。选 SSH 或 NFS 时分别传 `ssh` 或 `nfs`。所有方式从同一任务列表返回 `queued`、`running`、`succeeded` 或 `failed`。相同活动请求返回原任务，同一节点上其他权重准备返回 `409 OLLAMA_NODE_TRANSFER_BUSY`。失败后点击「续传权重」，或空请求体调用 `POST /ollama-nodes/{id}/transfers/{job_id}/retry`，使用 32 位小写十六进制任务 ID。运行中的任务可安全重试请求，成功的任务返回 `409 OLLAMA_NODE_WEIGHT_RETRY_NOT_FAILED`。认证、节点权限和旧的 `/downloads` API 保持兼容。

Administrators use **Remote Node Backends → Prepare model weights** and choose `hf`, `ms` or `ollama`, a model ID, and the download, NFS, or SSH method. POST `{"source":"hf","model_id":"org/repo","method":"download"}` to `/ollama-nodes/{id}/transfers`. Use `ssh` or `nfs` for the other methods. All appear in the same task list as `queued`, `running`, `succeeded`, or `failed`. A matching active request returns the existing job. Other preparations on the same node yield `409 OLLAMA_NODE_TRANSFER_BUSY`. Click **Resume weights** on a failed job or send empty-body `POST /ollama-nodes/{id}/transfers/{job_id}/retry`, using the 32-character lowercase hex ID. Repeating the request for an active job is safe. A successful job yields `409 OLLAMA_NODE_WEIGHT_RETRY_NOT_FAILED`. The previous `/downloads` API remains available.

SSH 根据目标确认的每个文件偏移与 SHA-256 清单续传。HF 和 ModelScope 重用同一 revision 的已下载文件及未完成文件，源站接受 Range 时按字节续传。Ollama 重用其下载器保留的 blob 与分片。NFS 重新校验共享。主节点重启后队列重新接管未完成任务。切换方式时，各方式仍使用各自的暂存文件及对应校验，原来源的部分数据不拼接。响应的 `bytes_received` 和 `bytes_total` 为字节；目标下载若只能获取比例，则通过 `progress` 返回 0 至 1，分母未知时 `bytes_total=null`。

SSH resumes from per-file target offsets validated against the SHA-256 manifest. Hugging Face and ModelScope reuse complete and partial files from the same revision, resuming by byte when the upstream supports Range. Ollama reuses blobs and partial layers retained by its downloader. NFS revalidates the shared files. The persistent queue picks up unfinished jobs after restarting the controller. Each method keeps its own staging and validation, so switching methods does not splice partial data from the previous source. `bytes_received` and `bytes_total` are bytes. `progress` gives a 0–1 fraction for target downloads when available. An unknown total is `null`.

### 分节点 OCR / Remote node OCR

`POST /scheduler/api/v1/ollama-nodes/{id}/ocr` submits one image to the QA Ollama runtime of a ready managed node. It uses the node's existing Model Hub weights. The request can cold-start an installed model with an OCR-sized context even if that model is absent from the live generation catalog. It does not download weights. Prepare weights through the node's transfer API before calling it.

使用 VOS 管理员 Bearer 令牌。路径 `id` 取节点 ID。JSON 请求需要 `model`（目标 Ollama 的模型引用，1 至 256 字符，由字母数字及 `._:/-` 组成）、`image`（标准 Base64 的 PNG、JPEG 或 WebP，解码后最多 10 MiB，不含 Data URL 前缀）和 `prompt`（非空 OCR 提示，UTF-8 最多 1024 字节）。请求禁止额外字段。每次提交一张图片，固定使用 4,096 上下文、最多生成 2,048 token，非流式等待，首次加载由 Ollama 检测停滞，持续读取期间没有固定总时限。成功返回 `{"code":"OK","data":{"text":"..."}}`，`text` 可为空字符串。

Send a VOS administrator bearer and the managed node's `id`. JSON requires `model` (the installed Ollama reference, 1–256 ASCII letters, digits or `._:/-`), `image` (standard Base64 PNG, JPEG or WebP, no data-URL prefix, up to 10 MiB decoded), and a nonblank `prompt` of up to 1,024 UTF-8 bytes. Additional fields are rejected. The non-streaming response waits while weight reads advance and returns `{"code":"OK","data":{"text":"..."}}`; `text` may be empty. Inference uses 4,096 context tokens and generates up to 2,048 tokens.

422 `INVALID_REQUEST` 表示请求无效；401/403 表示需要有效管理员权限；404 表示节点不存在；409 `OLLAMA_NODE_TRANSFER_BUSY` 表示权重正在变更，可等待后再试；413 `OLLAMA_OCR_IMAGE_TOO_LARGE` 表示图片或请求过大；502 `OLLAMA_OCR_INFERENCE_FAILED` 表示目标推理失败，包括未安装权重；503 `OLLAMA_NODE_UNAVAILABLE` 表示节点不可用。 / Errors include 422 for invalid input, 401/403 for administrator authentication, 404 for an unknown node, 409 while a weight job is active, 413 for oversized input, 502 for an inference failure including missing weights, and 503 when the target is unavailable.

所有上游和分节点的网关示例、试聊均使用目录完整模型 ID（如 modelinfer/模型名、ollama-node-节点ID-角色/模型名），无需 X-VRouter-Upstream。旧请求头仍可用。Console 使用分享页的服务模型 ID，Token Mesh 使用「我的模型」中的 ID。接口不变。

Gateway examples and Playground use the full catalog ID for every upstream and worker, such as modelinfer/MODEL or ollama-node-NODE_ID-ROLE/MODEL. X-VRouter-Upstream remains optional. Use the service model ID for Console and the ID in My Models for Token Mesh. The API is unchanged.
