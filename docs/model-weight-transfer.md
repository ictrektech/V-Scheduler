# 跨节点模型权重传输规范 / Cross-node model weight transfer


## 应用如何选择传输方式 / Choose a transport

应用使用自己的 Scheduler 服务 Bearer 令牌读取 `GET /managed-nodes`。`app_model_hub_local=true` 选择复用目标节点 Model Hub。否则，`app_model_hub_nfs=true` 优先只读 NFS，`false` 走复制。已有设置保持原行为。应用后端启动后，查询 `GET /backend-deployments/{id}/model-hub`。

| `weight_transport` | 应用准备方式 |
| --- | --- |
| `local` | 已只读挂载目标节点的 Model Hub 权重目录，容器内为 `/modelhub-shared/export/hf`、`/modelhub-shared/export/ms` 和 `/modelhub-shared/ollama/models`。 |
| `nfs` | 已挂载主节点只读 NFS，容器内为 `/modelhub-shared`。 |
| `ssh` | 从主节点通过托管 SSH 复制到应用后端的持久卷。 |
| `copy` | 通过 VOS 集群通道复制到应用后端。 |

两种共享方式均使用 `source=shared` 和 `shared_path`，路径相对于 `/modelhub-shared`。缺少文件或 SHA-256 不符合时，回退到复制。现有模型来源以传输回执为准。复用目标节点模式要求目标机先通过「分节点后端」部署节点后端，或已有同一 Profile 的 VOS V-Scheduler。先在目标 Model Hub 准备 HF、MS 或 Ollama 权重。现有应用后端停启后应用新挂载。只挂载导出子目录，应用私有卷与 Model Hub 的注册状态保持隔离。

Use the application service Bearer token to read `GET /managed-nodes`. `app_model_hub_local=true` selects the target node Model Hub. Otherwise, `app_model_hub_nfs=true` prefers read-only NFS, and `false` selects copying. After deploying the app backend, query `GET /backend-deployments/{id}/model-hub`. `weight_transport` is `local` for read-only target weights at `/modelhub-shared/export/hf`, `/modelhub-shared/export/ms` and `/modelhub-shared/ollama/models`, `nfs` for the primary share at `/modelhub-shared`, `ssh` for managed SSH copying, or `copy` for cluster-channel copying. Shared files use `source=shared` and paths relative to `/modelhub-shared`. Copy when file validation fails. Prepare HF, MS or Ollama weights in the target Model Hub provided by Remote Node Backends or a matching existing VOS V-Scheduler installation before starting the app backend. Stop and start an existing app backend to apply the mount. The transfer receipt identifies how an existing model was prepared.

选择「复用目标节点 Model Hub（无需 NFS）」后立即检查后端。缺少可用后端时，点击弹窗中的「去部署」。部署就绪后返回节点设置，检查通过才可保存。新节点可先登记连接，再部署。

Selecting Reuse target Model Hub (no NFS) immediately checks the backend. If no usable backend is found, choose Go to deployment in the dialog. When the deployment is ready, return to node settings. Saving requires a successful check. For a new node, register its connection before deployment.

管理员可通过 `POST /managed-nodes/model-hub-check` 或 `POST /managed-nodes/{id}/model-hub-check` 用新增或编辑节点的同一 JSON 草稿检查后端，检查不写入设置。字段 `data.target_model_hub_available` 为布尔值，`false` 表示未部署后端。显式保存本地复用时会重新检查，未部署返回 `409 NODE_MODEL_HUB_REQUIRED`。已有服务或权重目录不可用返回 `409 NODE_MODEL_HUB_UNAVAILABLE`，Profile 不匹配返回 `409 NODE_MODEL_HUB_PROFILE_MISMATCH`，均不写入设置。连接或 Docker 查询失败返回 `502 NODE_SSH_FAILED` 或 `NODE_MODEL_HUB_CHECK_FAILED`，应用部署前仍应读取该部署的 `/model-hub`。

Administrators can use `POST /managed-nodes/model-hub-check` or `POST /managed-nodes/{id}/model-hub-check` with the JSON draft for create or update. The check leaves node settings intact. `data.target_model_hub_available` is true for a reusable backend and false when none is detected. Explicitly saving local reuse rechecks availability and returns `409 NODE_MODEL_HUB_REQUIRED` if the backend is absent, `409 NODE_MODEL_HUB_UNAVAILABLE` if the existing backend or its exports cannot be used, or `409 NODE_MODEL_HUB_PROFILE_MISMATCH` for an incompatible Profile. These errors leave settings intact. SSH or Docker failures return `502 NODE_SSH_FAILED` or `NODE_MODEL_HUB_CHECK_FAILED`. Before preparing weights, still query the deployment’s `/model-hub` endpoint.

## 宿主机挂载 / Host mounts

启用 NFS 后，新部署的 SSH 应用后端可直接从 `/modelhub-shared` 打开权重。支持部署通道的应用可用 `GET /backend-deployments/{id}/model-hub/models/{model_id}/manifest` 让 worker 从 NFS 或目标节点 Model Hub 生成清单。该接口不传输权重。由 Scheduler 调度的模型仍须完成应用校验和执行器登记。

With NFS enabled, newly deployed SSH application backends can open weights directly under `/modelhub-shared`. Applications that implement the deployment channel can request a worker-generated manifest from either NFS or the target Model Hub via `GET /backend-deployments/{id}/model-hub/models/{model_id}/manifest`. The request sends no weight bytes. Models dispatched by Scheduler still require application verification and executor registration.

下表适用于托管 SSH 节点。`<hub-root>` 是 VOS 安装配置「模型共享目录」的实际宿主机路径，对应 `MODEL_HUB_SHARED_MODELS_PATH`，默认 `/data/vos_workspace/model_hub`。`<owner>` 是分节点后端组的拥有者标识，`<deployment-id>` 是应用后端部署 ID。

This table covers managed SSH nodes. `<hub-root>` is the actual host path set by **Shared Models Directory** (`MODEL_HUB_SHARED_MODELS_PATH`) in the VOS installation. Its default is `/data/vos_workspace/model_hub`. `<owner>` identifies the owner of the remote backend group, and `<deployment-id>` is the application backend deployment ID.

| 场景 / Scenario | 宿主机上的来源 / Host-side source | 容器挂载 / Container mount |
| --- | --- | --- |
| 主节点 VOS Model Hub / Primary VOS Model Hub | 主节点的 `<hub-root>`，可在安装时选择 NAS 公共目录 / Primary host’s `<hub-root>`, which can be a NAS public directory selected at install time | Docker bind mount → `/data`（读写 / read-write） |
| 注入独立分节点后端 / Standalone remote backend | 目标 Docker 创建 `v-scheduler-ollama-node-<owner>-data` 命名卷，目标机无需 VOS / Named volume created by Docker on the target, which can run without VOS | Model Hub 和 Ollama 共用卷 → `/data`（读写 / read-write），Ollama 使用 `/data/ollama/models` |
| 复用目标节点 Model Hub (`local`) / Reuse target Model Hub | 目标机上面的独立后端卷，或目标机自身 VOS 实例的 `<hub-root>` / Target Docker volume above, or the target VOS instance’s own `<hub-root>` | 仅挂载 `export` 和 `ollama/models` → `/modelhub-shared/export` 和 `/modelhub-shared/ollama/models`（只读 / read-only）。命名卷用 Docker `volume-subpath`，宿主机目录用 bind mount。 |
| 主节点只读 NFS (`nfs`) / Primary read-only NFS | VOS 解析出的 `<nfs-server>:<hub-root>` → **目标宿主机** `/var/lib/v-scheduler/model-hub/<deployment-id>` / Resolved NFS source → mount point on the **target host** | Docker 将目标宿主机的 NFS 挂载点 bind 到 `/modelhub-shared`（只读 / read-only）。独立分节点后端组走相同的挂载方式，目录末段使用 `<owner>`。 / Standalone remote backends use `<owner>` for the final path segment. |
| 应用后端 SSH 复制 (`ssh`) / SSH copy to an application backend | 目标 Docker 卷 `vs-backend-<deployment-id>-data` / Private Docker volume on the target | `/data`（读写 / read-write），复制权重落在 `/data/weight-transfers/<transfer_id>/<file_id>/<basename>`。此方式无需共享挂载。 / Copied weights are stored under this path without a shared mount. |

V-Scheduler 通过托管 SSH 在目标机执行 NFS 挂载，确认实际来源和 `ro` 后再让 Docker 挂入容器。权重路径保留 `export/hf`、`export/ms` 和 `ollama/models` 的分类。向独立分节点 **Model Hub** 发起的 SSH 复制和目标直下载会入库到它的 `/data`，应用后端的复制回退则写入上表所列的应用私有卷。使用共享挂载的应用仍可使用自己的 `/data`。删除应用部署默认保留私有卷里的权重，显式清理仅删除该卷中的 `/data/weight-transfers`。

V-Scheduler mounts NFS over managed SSH on the target and verifies the source and `ro` flag before bind-mounting it into Docker. The `export/hf`, `export/ms` and `ollama/models` layout is preserved. SSH copies and direct downloads requested by the standalone node **Model Hub** publish into its own `/data`. Application copy fallback writes to the application's private volume above. An application using a shared mount can still use its own `/data`. Removing an application deployment retains its private weights by default. Explicit cleanup deletes only `/data/weight-transfers` in that volume.

在运行容器的宿主机上执行以下只读命令，替换示例参数。`docker inspect` 显示挂载来源、容器路径和读写状态。命名卷的实际宿主机路径以 `docker volume inspect` 为准。NFS 用 `findmnt` 确认源和 `ro`，应用可用 `GET /backend-deployments/{id}/model-hub` 确认实际 `weight_transport`。

Run these read-only commands on the host running the container, substituting the example arguments. Docker reports the mount source, container path and read/write status. Inspect a named volume for its actual host path, and use `findmnt` to confirm the NFS source and `ro` flag. An application can verify the effective `weight_transport` with `GET /backend-deployments/{id}/model-hub`.

```sh
docker inspect --format '{{range .Mounts}}{{printf "%s %s %s -> %s (rw=%t)\n" .Type .Name .Source .Destination .RW}}{{end}}' '<container>'
docker volume inspect --format '{{.Mountpoint}}' '<volume>'
findmnt --mountpoint '/var/lib/v-scheduler/model-hub/<deployment-id>' --output SOURCE,TARGET,FSTYPE,OPTIONS
```

## 入口与认证 / Entry point and identity

在 V-Scheduler 打开「API 文档 → 跨节点模型权重传输」。该标签提供接口索引、请求和响应字段，并可下载本规范。

Open **API Documentation → Cross-node model weight transfer** in V-Scheduler for the endpoint index, request and response fields, and this downloadable guide.

- VOS 同域 / VOS same origin: `https://<vos-host>/api/com.ictrek.v-scheduler/scheduler/api/v1`
- 内部服务 / Internal service: `http://v-scheduler:38120/api/v1`
- 下表从 `/backend-deployments/{id}` 开始，`id` 取实际运行中的部署 ID。每次请求使用 `Authorization: Bearer <scheduler-service-token>`。应用服务身份只能操作本应用的部署，管理员通过 VOS 登录操作。Image Studio 的浏览器管理员调用应用自己的准备接口，由应用后端使用其 Scheduler 服务身份。
- Paths below start at `/backend-deployments/{id}`, using the running deployment's ID. Send the application's Scheduler service bearer on each request. Application identity is scoped to its own deployment. VOS administrators use their VOS session. Image Studio's browser sends preparation requests to Image Studio, which uses its Scheduler service identity.

## 顺序及数据格式 / Sequence and payloads

| Method and suffix | Request / 请求 | Success `data` / 成功结果 |
| --- | --- | --- |
| `GET /model-hub` | Probe the target mount / 探测目标共享挂载 | `state` is `ready` or `unavailable` |
| `GET /model-hub/models/{model_id}/manifest` | For `local` or `nfs` and a worker with catalog support. Empty body / 适用于目标 Model Hub 和 NFS，共享清单由 worker 生成，空请求体。 | Shared manifest with `model_id`, `source=shared` and `files[]` ready to submit. / 可直接提交的共享清单。 |
| `POST /transfers` | JSON manifest / JSON 清单 | Transfer receipt / 传输回执 |
| `GET /transfers/{transfer_id}` | Read the current offset after an interruption / 断线后读取当前偏移 | Transfer receipt |
| `PUT /transfers/{transfer_id}/files/{file_id}?offset=<bytes>` | `Content-Type: application/octet-stream`, 1 byte to 1 MiB / 二进制原始数据 | `received_bytes` |
| `POST /transfers/{transfer_id}/complete` | Empty body; verify size and SHA-256 on the worker / 空请求体，在 worker 上校验完整长度与摘要 | Transfer receipt with `verified: true` |
| `GET /models` | Empty request / 空请求 | `items[]` with `deployment_id`, `model_id`, `executor_id`, `node_id`, `profile`, `task_type` / 当前可选的模型部署 |
| `POST /models` | JSON `{"model_id":"sd-turbo","transfer_id":"<receipt id>"}` | `executor_id`, `node_id`, `profile`, `model_limits`, `model_parameters` |
| `DELETE /models/{model_id}` | Empty body. Worker must support model deletion. / 空请求体，需要支持删除的 worker。 | `deleted_transfers` is the number of staged or verified transfer records removed. / 本次清理的未完成及已校验传输记录数。 |

共享就绪时使用 `source: "shared"` 并在每个文件填相对于 Model Hub 根目录的 `shared_path`。若挂载探测为 `unavailable`，或共享准备返回 `409 BACKEND_SHARED_MODEL_HUB_UNAVAILABLE`，创建新的复制清单时省略 `source` 和所有 `shared_path`。传输和校验必须用同一部署的回执。

Use `source: "shared"` with a per-file `shared_path` relative to the Model Hub root when the share is ready. On `unavailable` or `409 BACKEND_SHARED_MODEL_HUB_UNAVAILABLE`, begin a copy manifest with both `source` and `shared_path` omitted. Use the receipt from that same deployment for upload and verification.

本地复用时，支持该接口的 worker 可以从已发布目录直接生成清单，主节点无需持有权重。以 `GET /model-hub/models/sd-turbo/manifest` 为例，将响应 `data` 传给 `POST /transfers`，再完成校验并登记。文件路径相对 `/modelhub-shared`。HF / MS 保留各仓库的 `snapshots/<revision>` 和 `current`，Ollama 保留 `blobs` 和 `manifests`。只能查询 worker 支持的模型 ID 或 `model_id@variant`。缺少挂载或文件返回 `409 BACKEND_SHARED_MODEL_HUB_UNAVAILABLE`，老 worker 未实现返回 `404 BACKEND_TRANSFER_NOT_FOUND`。此时可用主节点现有权重继续复制。

For local reuse, a compatible worker describes files from its published directories without requiring weights on the primary node. Call `GET /model-hub/models/sd-turbo/manifest`, submit its `data` to `POST /transfers`, then verify and register. Paths are relative to `/modelhub-shared`. HF and ModelScope retain `snapshots/<revision>` and `current` for each repository. Ollama retains `blobs` and `manifests`. Use a worker-supported model ID or `model_id@variant`. A missing mount or file returns `409 BACKEND_SHARED_MODEL_HUB_UNAVAILABLE`. Workers without this route return `404 BACKEND_TRANSFER_NOT_FOUND`. Use existing primary-node weights for a copy in either case.

Example copy manifest / 复制清单示例（文件名、长度与摘要用实际值）:

```json
{
  "model_id": "sd-turbo",
  "files": [{
    "file_id": "model",
    "path": "sd_turbo.safetensors",
    "size_bytes": 4096,
    "sha256": "0000000000000000000000000000000000000000000000000000000000000000"
  }]
}
```

- 按实际模型 ID（Image Studio 使用 `model_key[@variant]`）列全文件，包括主权重的 `model` 和该模型需要的辅助角色。每个 `file_id` 唯一。Image Studio 的角色 ID 为小写字母开头，最多 64 字符，由小写字母、数字和下划线组成。API 清单限 64 KiB、1–32 文件，每个文件 1 字节至 1 TiB。填写 64 位小写十六进制 SHA-256。
- `path` 只填目标文件原始 basename，长度 1–200 字节，禁止目录分隔符、控制字符和点开头的名字。清单不提供绝对路径、挂载参数、宿主机地址或 SSH 凭据。
- Include all required model files and roles (Image Studio uses `model_key[@variant]` and reserves `model` for the main weight). Use unique file IDs. Image Studio role IDs match `[a-z][a-z0-9_]{0,63}`. Manifest limit is 64 KiB, 1–32 files, each 1 byte–1 TiB. Use lowercase SHA-256 hex.
- `path` is the original filename only, 1–200 bytes. Directory separators, control characters and leading dots are rejected. Host paths, mount options, addresses and SSH credentials are outside the manifest.

Scheduler 成功信封中的 `data` 含 `transfer_id`、`model_id`、`source`（`copy` 或 `shared`）、`verified` 和 `files[]`，每个文件回执含 `file_id`、`received_bytes`。复用相同清单可继续同一传输。每次按回执的字节偏移继续写，从 0 开始，禁止跳过空洞或超出长度。中断后查询实际偏移，已接收区间仅允许重复上传相同字节。短暂通道错误可退避后查询回执。目标校验成功后才能登记。符合目标和资源预算要求时可直接登记，匹配实测校准时采用校准策略。校验失败先核对源文件及摘要，避免覆盖已登记的健康传输。

In the Scheduler success envelope, `data` has `transfer_id`, `model_id`, `source` (`copy` or `shared`), `verified`, and `files[]` with `file_id` and `received_bytes`. Begin again with the same manifest to resume it. Continue from the returned byte offset, starting at zero. Writes cannot skip ahead or exceed the declared size. Re-query the receipt after interruption. Retries of received data must match the persisted bytes. Back off after a transient channel failure, then query again. Register only once verified. A verified model can register under the direct policy when the target and budgets qualify. A matching measured calibration supplies the calibrated policy.

| Failure / 失败 | Recovery / 处理 |
| --- | --- |
| 401 / 403 | Verify identity and deployment access / 检查身份和部署权限 |
| 404 `BACKEND_TRANSFER_NOT_FOUND` | Check the deployment and IDs; recreate from the same manifest if absent / 核对部署及 ID，缺失时重建原清单 |
| 409 `BACKEND_STATE_CONFLICT` | Wait for the deployment to run / 等待部署进入运行状态 |
| 409 `BACKEND_TRANSFER_CONFLICT` | Re-read offsets and check completeness / 重读偏移并检查文件是否已完整 |
| 409 `BACKEND_TASKS_ACTIVE` | Wait for jobs using this model to finish before deleting / 等待使用该模型的任务结束后再删除 |
| 409 `BACKEND_MODEL_DELETING` | Retry pending deletion before preparing or dispatching this model / 完成该模型的待处理删除后再准备或调度 |
| 409 `BACKEND_MODEL_DELETE_UNSUPPORTED` | Update the deployment's worker image / 更新该部署的计算后端镜像 |
| 413 / 415 | Keep chunks within 1 MiB and set their content type / 校验分块长度、使用正确 Content-Type |
| 422 `BACKEND_TRANSFER_INVALID` | Check fields, model roles, file bytes and SHA-256 / 检查清单、文件角色、内容和摘要 |
| 429 / 502 | Back off, then read the receipt before sending more bytes / 退避并读取回执后再续传 |

## 分节点策略 / Node policy

应用读取 `GET /backend-deployments/{id}/model-hub`。响应包含 `state`（`ready` / `unavailable`）、实际 `weight_transport` 和 `configured_transport`。配置值为 `nfs`、`local`、`ssh`，集群复制为 `copy`。只读 NFS 使用主节点核验的固定版本。重配期间，`GET /backend-deployments/{id}/models` 隐藏旧登记，新的任务请求返回 409 `BACKEND_STATE_CONFLICT`。已接收任务可继续使用原权重。

Applications read the configured and observed sources from `GET /backend-deployments/{id}/model-hub`. The fields are `state` (`ready` or `unavailable`), `weight_transport` and `configured_transport`. Configured values are `nfs`, `local`, `ssh`, or `copy` for a cluster deployment. NFS serves the exact revision verified on the primary. While reconfiguring, the model list omits old bindings and new admission returns 409 `BACKEND_STATE_CONFLICT`. Accepted work retains its previous weights.

只有同一应用的服务身份或调度管理员可以使用部署作用域内的目标 Model Hub。目标必须是启用了自管 Model Hub 的 SSH 节点，部署正在运行且能访问只读导出目录。

Use the owning application's Scheduler service bearer or an authorized administrator bearer. A target Model Hub must be configured on a running SSH deployment with a verified read-only export mount.

| Method and suffix under `/backend-deployments/{id}/model-hub` | Request | Response `data` |
| --- | --- | --- |
| GET `/models` | no query or body | `{items: [{model_id, version, files}]}` of ready local models. `files` is an array of repository-relative paths or null. |
| GET `/downloads` | no query or body | `{items: [...]}` of current Model Hub download tasks. `task_id`, `model_id` and `phase` identify the task. `bytes_received`, `bytes_total` and `error_code` may be absent or null. |
| POST `/downloads` | JSON `{"source":"hf","model_id":"owner/repo","files":["model.safetensors"]}`. Source is `hf` or `ms`. Omit `files` to request the repository, or send 1–256 paths to append selected files. | `{task_id, model_id}`. This starts an asynchronous download. Poll GET for `PENDING`, `DOWNLOADING`, `VERIFYING`, `READY` or `FAILED`. |

不可用的部署或挂载返回 409/503，使用 `BACKEND_TARGET_MODEL_HUB_UNAVAILABLE`。目标拒绝请求时转发 HTTP 状态并返回 `BACKEND_TARGET_MODEL_HUB_REJECTED`。等待当前下载完成后按缺少的文件再次提交。下载就绪后按本页传输回执接口登记执行器。

An unavailable deployment or mount returns 409/503 with `BACKEND_TARGET_MODEL_HUB_UNAVAILABLE`. A target-side rejection retains its HTTP status and returns `BACKEND_TARGET_MODEL_HUB_REJECTED`. Wait for any existing download, then retry with the required files. Use the transfer receipt flow above to register the executor after download.

## Image Studio 实现 / Image Studio implementation

管理员从 Image Studio 的计算节点页面准备模型，或用 `POST /api/v1/compute/deployments/{deployment_id}/models` 提交 `model_key` 与可选的 `model_variant`。应用按节点配置决定自动复用 NFS、在目标下载或按回执续传，并登记。浏览器无需接触通道密钥。worker 的默认路径为：

The administrator uses Image Studio's compute page or `POST /api/v1/compute/deployments/{deployment_id}/models` with `model_key` and optional `model_variant`. The application follows the node policy for NFS reuse, target downloads or copying, and registers the model. Worker storage defaults to:

```text
$IMAGE_STUDIO_DATA_DIR/weight-transfers/<transfer_id>/
  manifest.json
  verified.json
  <file_id>/<filename>
```

默认 `IMAGE_STUDIO_DATA_DIR=/data`。这是 Image Studio worker 的持久化布局，其他应用按自身 worker 的持久存储实现相同接口。主应用以回执为准，运行时仅使用已校验文件。共享模式使用只读 `/modelhub-shared`，只为验证及登记保存记录，无需重复写入权重副本。

`IMAGE_STUDIO_DATA_DIR` defaults to `/data`. This is Image Studio's worker layout. Other applications implement the same channel contract with their own worker persistence. The worker uses verified files for execution. Shared mode reads the read-only `/modelhub-shared` mount and persists verification metadata without copying weights.

删除接口清理目标端指定模型的所有传输记录和本地副本，再解除调度登记。目标端保留主节点、NFS 和目标节点 Model Hub 的共享文件。中途中断时重试相同的 `DELETE`，成功回执允许返回零。Image Studio 的管理员界面和 `DELETE /api/v1/compute/deployments/{deployment_id}/models/{model_id}` 使用这条流程。

Deletion removes this model's transfer records and copied weights from the target, then removes its scheduling registration. It preserves shared files on the primary node, NFS, and the target Model Hub. Retry the same `DELETE` after an interruption. A successful retry may report zero. Image Studio's administrator UI and `DELETE /api/v1/compute/deployments/{deployment_id}/models/{model_id}` use this flow.

SSH 分节点使用主节点 NFS 时，GET /backend-deployments/{id}/model-hub 会核对宿主机和容器实际挂载。挂载丢失时暂停分配（BACKEND_RUNTIME_PENDING）。执行中任务结束后，控制器重新挂载并按需重启受影响的算力容器。若持续不可用，请检查主节点 NFS 导出、网络和副节点挂载权限。接口字段不变。

For SSH nodes using primary NFS, GET /backend-deployments/{id}/model-hub checks the actual host and container mounts. A missing mount suspends assignments (BACKEND_RUNTIME_PENDING). Once active attempts drain, the controller remounts storage and restarts the affected compute container if needed. If unavailable, check the primary NFS export, network and worker mount permissions. API fields are unchanged.
