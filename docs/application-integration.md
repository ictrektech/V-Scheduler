# V-Scheduler 统一接入指南

> **Complete API index / 完整 API 索引:** [api-reference.md](api-reference.md) covers registration scheduling modes (including `"scheduler": {"mode": "direct"}`), permission boundaries and every shipped gateway/controller/weights operation. The three application API tabs display the same OpenAPI contracts.

本文是应用和模型服务的统一操作入口，覆盖原 V-Router 模型调用、V-Scheduler 调度接管、vLLM 主动注册，以及是否由本 Scheduler 调度。VOS 安装统一应用 `com.ictrek.v-scheduler`；网关、调度器和模型仓库均由该应用提供。

- [Auto 自动选模型、界面勾选与配置 API](auto-routing.md)
- [可选计算启动/停止 API](application-compute-controls.md)
- [选择接入方式与调度策略](#integration-mode)
- [地址、端口与身份](#addresses-and-identity)
- [一个推理实例的完整接入流程：服务管理、模型路由与调度](#managed-inference)
- [节点、应用、预算与停止的统一生命周期](#unified-lifecycle)
- [vLLM 主动注册、public/private 与生命周期](#vllm-registration)
- [启用本实例调度](#scheduled-vllm)
- [仅路由外部独立资源](#external-vllm)
- [同步许可与异步任务](#application-contract)
- [共享模型目录](#shared-models)
- [远端节点与当前能力边界](#remote-nodes)
- [推理排队、模型驻留与服务关联](#inference-queue-residency)
- [上线验收](#acceptance)

<a id="integration-mode"></a>
自动绑定的成功条件是应用返回 `configured: true`，且正整数 `binding_revision` 等于当前下发值。HTTP 200、私有文件存在或旧 revision 均不表示新版已接入；控制器继续按现有周期幂等重试，不改用其他地址或放宽身份、校准与停止核验。应用升级、模型列表变化和工作进程换代后必须重新确认当前回执。

## 选择接入方式与调度策略

| 需求 | 接入方式 | 谁负责资源 |
|---|---|---|
| 只调用统一目录里的模型 | 使用网关 `/v1/*`；普通调用方不另申请许可 | 网关执行该模型已批准的策略 |
| 同时管理服务卡片、统一调用并调度资源 | 按[完整接入流程](#managed-inference)登记同一实例，分别完成管理契约、网关注册与资源批准 | 实际执行节点的 Scheduler 资源池 |
| 将 vLLM 等模型加入统一目录 | 启动就绪后主动注册，运行期心跳，退出注销 | 注册本身不纳管算力 |
| 让本 Scheduler 调度同步或流式计算 | 批准实际节点、executor、服务身份及逐模型 `permit` 策略 | 网关在实际节点申请、续租及释放许可 |
| 只路由外部独立运行的模型，不交给本 Scheduler 调度 | 管理员批准注册策略 `scheduler.mode=cloud` | 外部服务运行方负责容量、并发与停止 |
| 本应用自己执行异步重任务 | 保留业务任务与输出 API，使用 `/tasks` 和受控 executor | Scheduler 排队与预约，业务运行时执行并确认停止 |
| 完全自行调用和管理模型 | 直接使用模型服务自己的 API，无需注册 | 该服务运行方负责；不计入本 Scheduler 调度 |

**注册、可见性、调度是三件独立的事。** `visibility=public/private` 只决定哪些身份能看到和调用模型，不决定调度模式。注册成功、URL 位于远端、页面显示健康，也不代表资源已由 Scheduler 纳管。

当前“是否启用调度”通过已批准的实例策略和逐模型配置表达，不是普通模型用户可随意切换的开关。统一 VOS 包保留 `V_ROUTER_SCHEDULER_REQUIRED=true`，不能为单个服务关闭全局准入。`cloud` 是现有协议对外部独立资源的策略名称，也可用于经管理员确认由其他运行方管理的自建远端 vLLM；不能用它豁免本机或同一纳管资源池的计算。

<a id="addresses-and-identity"></a>
## 统一应用的地址与依赖

需要统一模型与调度服务的 VOS 客户端依赖 `com.ictrek.v-scheduler`；打包时从当前已发布 Release / App Store 解析依赖版本，不再声明必需依赖独立 `com.ictrek.v-router`。接管旧 Router 时按[原位迁移步骤](unified-application.md#retain-the-original-gateway-data-in-place)保留原数据；与旧服务共存时避免端口冲突及同一目录的双写。HybRAG 的 PGV 为唯一必需依赖，Scheduler、旧 Model Hub 和云端模型按可用服务接入。

| 调用方 | 模型 API base | 调度 API base |
|---|---|---|
| VOS 后端容器 | `http://v-scheduler:8080/v1` | `http://v-scheduler:38120/api/v1` |
| 同域前端 | `/api/com.ictrek.v-scheduler/v1` | `/api/com.ictrek.v-scheduler/scheduler/api/v1` |
| 局域网服务 | `http://<vos-host>:22888/v1` | `http://<vos-host>:22888/scheduler/api/v1` |

下文 `/tasks`、`/permits`、`/executors` 等短路径均相对于调度 API base。网关 `/api/v1/*` 保留模型与上游管理含义。 普通已验证用户可通过网关 `GET /api/v1/models` 读取 `{models:[...]}` 能力目录，包含 `qualified`、`upstream_id`、`capabilities`、`endpoints`，按当前身份过滤可见性；`GET /v1/models` 是仅含模型 ID 的 OpenAI 兼容列表。控制器 `38120/api/v1/models` 不存在，不能用来发现模型。 管理目录按 `qualified + upstream_id` 区分模型实例，每个来源保留自己的设置；`/v1/models` 仍按完整 qualified ID 去重。不同前缀下的同名原生模型不会合并。旧网关别名和旧同域路径为已有客户端保留兼容；控制器直连地址是上表中的正式调度入口。

模型目录会用正序云端域名或 IP 发布模型 ID。使用 `/v1/models` 的 `id` 或管理目录的 `qualified` 发起推理，客户端可用 `name` 作显示标签。旧反序 ID 仍可调用。正序与已有 ID 冲突时沿用已有 ID，避免把请求发给不同上游。固定上游调用仍使用管理目录的 `upstream_id` 和原生 `id`。

VOS 本机资源采集内置于应用，无需应用开发者部署独立 Agent；外部节点通过所属 VOS 应用发现和管理，复用其已有监控；Scheduler 预算规划不直接授予执行权限，远端调度控制待验证，见[VOS 节点管理](node-management.md)。用户无需 SSH 或另装 Agent。自动发现模型不等于批准计算，仍需实际峰值预算与执行器授权。


同一容器网络的首选网关别名为 `v-scheduler:8080`，避免与旧独立 Router 的 `v-router` 兼容别名混淆。调度经网关代理时使用 `http://v-scheduler:8080/scheduler/api/v1`。网关 `/api/v1/*` 是模型与上游管理，控制器直连 `/api/v1/*` 是调度管理；两者不可混用。

模型仓库内部入口为 `http://v-scheduler:6005/api/v1`，默认宿主机入口为 `http://<vos-host>:36005/api/v1`。所有九项内外端口、兼容别名及安装参数见 [README 端口表](../README.md#host-alias内部端口与宿主机端口)。应用内「API 文档 → 应用接入」显示当前安装配置的实际端口。

以下是 `docker-compose.yml` 实际声明的 host alias，所有 profile 共用；正式地址用于新接入，兼容地址用于已有客户端。`<vos-host>` 为安装该应用的宿主机 IP 或域名，外部端口是安装默认值，可在安装参数中修改。应用内「模型与网关 API」「模型管理 API」「应用接入」均显示正式与兼容地址及当前安装的实际映射端口；「调度管理 API」也列出控制器直连与新旧网关代理地址。

| 功能 | 正式 host alias:内部端口 | 兼容别名 | 宿主机 host:默认外部端口 |
|---|---|---|---|
| 统一推理 `/v1/*`、网关管理 `/api/v1/*`、界面 `/` | `v-scheduler:8080` | `v-scheduler-gateway:8080`、`v-router:8080`、`v-router-backend:8080` | `<vos-host>:22888` |
| 调度接管 `/api/v1/*` | `v-scheduler:38120` | `v-scheduler-backend:38120`、`v-scheduler-frontend:38120` | `<vos-host>:38120` |
| 模型仓库 `/api/v1/*`、`/openapi.json` | `v-scheduler-node-backend:6005` | `v-scheduler:6005`、`v-scheduler-model-hub:6005`、`v-scheduler-model-hub-backend:6005` | `<vos-host>:36005` |
| Ollama QA 原生管理 `/api/*` | `v-scheduler-ollama:11434` | `v-scheduler-ollama-qa:11434` | `<vos-host>:12434` |
| Ollama QA 推理 `/v1/chat/completions`、指标 `/metrics` | `v-scheduler-ollama:11535` | `v-scheduler-ollama-qa:11535` | `<vos-host>:12535` |
| Ollama Embedding 原生管理 `/api/*` | `v-scheduler-ollama:11435` | `v-scheduler-ollama-embedding:11434` | `<vos-host>:12435` |
| Ollama Embedding 推理 `/v1/embeddings`、指标 `/metrics` | `v-scheduler-ollama:11536` | `v-scheduler-ollama-embedding:11535` | `<vos-host>:12536` |
| Ollama Rerank 原生管理 `/api/*` | `v-scheduler-ollama:11436` | `v-scheduler-ollama-rerank:11434` | `<vos-host>:12436` |
| Ollama Rerank 推理 `/v1/rerank`、指标 `/metrics` | `v-scheduler-ollama:11537` | `v-scheduler-ollama-rerank:11535` | `<vos-host>:12537` |

新应用和已有应用后续适配均推荐使用正式名称 `v-scheduler`，通过端口区分三个入口；表中的其他兼容别名继续可用，现有配置继续可用。旧客户端自动绑定沿用已核验的兼容地址；支持 `canonical-v-scheduler-v1` 的 HybRAG / V-Sub 先确认能力再迁移正式地址，保留原凭据并递增 revision。V-Voice 从 0.0.22 起使用正式地址，后续版本（包括 0.0.30）不回退旧地址；模型资源仍独立核对实际运行设置与校准，不因地址兼容自动放宽预算。其他固定绑定仍按各自可信契约交接，不直接修改私钥或绕过来源校验。别名在 Docker `vos_default` 网络中解析；同一行的别名指向同一个容器，不会启动额外容器。调度、网关和界面由控制器提供，模型权重由节点后端管理，Ollama 容器内的三个进程各自监听独立端口。旧角色别名由节点后端按 HTTP Host 转发。新客户端不要只配置 `v-router`：若仍安装旧独立 Router，该兼容名可能解析到旧容器。`host.docker.internal` 是统一容器用于访问宿主机映射端口的 `host-gateway` 别名，不是服务入口。单个 Ollama 入口不替代统一网关的模型命名和调度策略。


| 凭据 | 用途 | 不能替代 |
|---|---|---|
| VOS 用户 Bearer / 管理员配置的网关 Key | 模型调用；有相应权限时注册服务 | 调度 submitter 凭据 |
| Scheduler 独立服务凭据 | 应用自己的任务、许可及批准的 executor | 浏览器用户身份、网关注册身份 |
| vLLM 自身 API Key | 网关访问上游 vLLM，放入受保护注册配置的 `api_key` | 网关调用者凭据 |
| 专用后台推理身份 | 如 HybRAG 的受限后台模型调用 | 注册、网关管理、调度管理员权限 |

不同应用使用各自的服务身份；私钥不进入浏览器、discovery、共享模型目录或日志。管理接口仍拒绝无效 Bearer；模型推理对无效 Key 仅给予匿名 public 权限，不能读取或调用 private 模型。注册 `scheduler` 策略需要管理员权限；普通身份提交该字段返回 403。私有模型由注册请求的真实身份决定 owner；系统级管理员注册器不能代替另一个用户创建其私有身份。后台可信交接见 [HybRAG 身份参考](hybrag-gateway-identity.md)。

<a id="anthropic-upstream-auth"></a>

## Anthropic 兼容上游：探测并保存鉴权方式

在 **模型与上游 → 添加上游／编辑上游** 选 **Anthropic 原生**，填上游 Base URL 和它自己的 API Key。**上游鉴权方式**默认是 **自动探测**；点击 **测试** 可看结果，点击 **保存** 才会写入配置。只接受 Bearer 的 vLLM 和使用 `x-api-key` 的 Anthropic 兼容服务都可接入。

- 网关端 **POST /v1/messages** 接受 `Authorization: Bearer <V-Scheduler Key 或 VOS token>` 或 `x-api-key: <同一凭据>`。同时提供两个头时，要获得有效身份，两者必须一致。网关使用单独配置的上游 `api_key`，不会转发客户端凭据；public/private 权限照常生效。
- 配置 API 接受 `auth_mode`：`auto`（缺省）、`bearer`、`x_api_key`。适用 `POST /api/v1/upstreams`、`POST /api/v1/upstreams/probe`、`PUT /api/v1/upstreams/{id}`、`POST /api/v1/registrations` 和缺失服务恢复时的完整心跳快照。用有权限的 VOS 身份设置。查看配置或测试结果时，`auth_mode` 是策略，`detected_auth_mode` 是确认的探测结果，`effective_auth_mode` 是实际使用的头；后两者可能为 `null`。接口不回显上游密钥。
- 自动探测只请求上游 `GET /models`，首个头返回 401/403 才尝试另一个。列表无需认证、不可用或与 `/messages` 要求不同时，请手动选择对应的头。未确认时沿用已确认结果，否则默认 `x-api-key`；未填密钥则不发鉴权头。推理请求不会换头重试。保存新地址或协议时，已有密钥的 Anthropic 配置要重新填写上游密钥。
- 现有上游可通过 **编辑上游 → 测试 → 保存** 或 `POST /api/v1/upstreams/{id}/refresh` 探测并记录；只测试不落盘。配置字段、错误和完整请求见应用内 **API 文档 → 应用接入／模型与网关 API**。

```sh
curl -sS http://v-scheduler:8080/api/v1/upstreams/probe \
  -H "Authorization: Bearer $VOS_TOKEN" -H 'Content-Type: application/json' \
  -d '{"name":"vLLM","base_url":"https://inference.example.com/v1","protocol":"anthropic","auth_mode":"auto","api_key":"<upstream-key>"}'
```

容器外将地址换成 `http://<vos-host>:22888`（默认映射端口）；VOS 同域页面使用 `/api/com.ictrek.v-scheduler` 前缀。确认返回 `ok: true` 及 `detected_auth_mode: "bearer"` 后，用相同请求字段发 `POST /api/v1/upstreams` 保存。若上游只能手动确定，改填 `"auth_mode":"bearer"` 或 `"x_api_key"`；无模型列表的服务可显式注册模型。

## API Key：安装后的生成、设置与修改

VOS 账户鉴权继续支持。应用已安装后，点击语言选择器旁的 **API Key**：

1. **个人 Key**：填写名称，默认不设到期时间，生成后立即复制。完整 Key 只返回一次，服务端只保存哈希，列表不回显。可在「我的 Key」撤销。
2. **模型专用 Key**：在模型的「模型设置 → 模型访问 Key」进入，或从顶栏选择模型。可生成、设置自己的 Key（16–512 个可打印 ASCII 字符）、替换或撤销。模型 Key 只授权该模型的 private 访问，不授予管理权限；轮换后旧 Key 立即失效。
3. **调用**：外部 Agent 的 Base URL 填 `http://<vos-host>:22888/v1`，API Key 填生成的 Key，不需要另外填写 VOS token。OpenAI 使用 `Authorization: Bearer KEY`，Anthropic 使用 `x-api-key: KEY`。VOS 内容器 Base URL 为 `http://v-scheduler:8080/v1`。

| 模型范围 | 无 Key / 乱写 Key | 有效个人 Key | 有效模型 Key / VOS token |
|---|---|---|---|
| public（含继承上游 public） | 可以调用；无效凭据仅视为匿名 | 可以调用 | 可以调用 |
| private（含继承上游 private） | 不可见、不可调用 | 按所属 VOS 用户当前权限 | 模型 Key 仅授权指定模型；VOS token 按原有用户权限 |

个人与模型 Key 都只用于模型发现和推理，不能修改上游、资源预算、public/private 或创建其他 Key。Key 所属账户被禁用或删除后，私有访问停止；VOS 身份服务不可用时也不会放行私有访问。管理 Key 的 API 必须使用 VOS 账户 token，API Key 不能代替它。public/private 的修改不自动轮换 Key。上游配置的 `api_key` 是厂商凭据，**客户端使用的是 V-Scheduler 的访问 Key**。

由 V-Scheduler 或 ModelInfer 应用身份登记的模型可由 VOS 管理员设置，模型 Key 由签发管理员的 VOS 账户持有。

```bash
GATEWAY=http://<vos-host>:22888
# VOS_TOKEN: 当前 VOS 账户 token，不要写入共享配置或日志。
# 创建个人 Key：只在本次响应的 api_key 字段返回完整 Key。
curl -fsS "$GATEWAY/api/v1/api-keys" -H "Authorization: Bearer $VOS_TOKEN" \
  -H 'Content-Type: application/json' -d '{"name":"External Agent","expires_in_days":0}'
# 只列出本人 Key 的元数据；用响应中的 id 撤销。
curl -fsS "$GATEWAY/api/v1/api-keys" -H "Authorization: Bearer $VOS_TOKEN"
curl -fsS -X DELETE "$GATEWAY/api/v1/api-keys/KEY_ID" -H "Authorization: Bearer $VOS_TOKEN"
# 为已有模型生成并替换 Key。access_key 字符串为设置自选 Key，null 为撤销。
curl -fsS -X PUT "$GATEWAY/api/v1/models/access-key" -H "Authorization: Bearer $VOS_TOKEN" \
  -H 'Content-Type: application/json' \
  -d '{"upstream_id":"deepseek","model":"api.deepseek.com/deepseek-flash","access_key":true}'
# 将生成结果中的 Key 安全设置为 KEY，外部 Agent 仅发送该 Key。
curl -fsS "$GATEWAY/v1/chat/completions" -H "Authorization: Bearer $KEY" \
  -H 'Content-Type: application/json' \
  -d '{"model":"api.deepseek.com/deepseek-flash","max_tokens":128,"messages":[{"role":"user","content":"Hello"}]}'
curl -fsS "$GATEWAY/v1/messages" -H "x-api-key: $KEY" -H 'anthropic-version: 2023-06-01' \
  -H 'Content-Type: application/json' \
  -d '{"model":"api.deepseek.com/deepseek-flash","max_tokens":128,"messages":[{"role":"user","content":"Hello"}]}'
```

### 应用注册时设置模型访问 Key

`POST /api/v1/registrations` 可在原有注册数据中加入 `access_key`，应用到本次提交的全部模型。`model_access_keys` 以原生模型 ID 为键，逐模型覆盖。值为 `true` 自动生成，字符串设置，`null` 撤销；省略时保留现有 Key。需要所属 VOS 用户 token。仍应按原有心跳契约续报；心跳不轮换 Key。

```bash
curl -fsS "$GATEWAY/api/v1/registrations" -H "Authorization: Bearer $VOS_TOKEN" \
  -H 'Content-Type: application/json' -d '{
    "service_id":"my-infer","base_url":"http://my-infer:8000/v1",
    "protocol":"chat_completions","visibility":"private",
    "models":[{"id":"chat-a","endpoints":["chat_completions"]}],
    "access_key":true,"heartbeat_timeout_seconds":90
  }'
# 多模型逐项覆盖示例：
# "model_access_keys":{"chat-a":"your-strong-model-key","chat-b":true}
# 新生成 Key 仅在响应 model_access_keys[].api_key 中返回一次。
# 日后修改：PUT /api/v1/models/access-key
# {"upstream_id":"registered-my-infer","model":"registered/chat-a","access_key":null}
```

请用实际模型目录返回的 `upstream_id` 和 `qualified` 替换示例。Key 不改变上游的调度、并发或资源预算策略，也不能绕过许可。

## DeepSeek Flash 的私有与公开调用

在「模型与上游」打开已添加模型的设置，选择公开、私有或继承上游。修改由模型所属上游的所有者或管理员操作。单模型设置覆盖上游默认值，同一上游其他模型继续使用自己的设置。接口为 `PATCH /api/v1/models`，使用 VOS Bearer，提交 `{"upstream_id":"deepseek","model":"api.deepseek.com/deepseek-flash","visibility":"private"}`。设为 `"public"` 切换公开，`null` 恢复继承。用实际目录返回的 `upstream_id` 与 `qualified` 替换示例。

容器内使用 `http://v-scheduler:8080`。局域网使用宿主机映射端口，默认 `22888`。VOS 同源客户端可用 `/api/com.ictrek.v-scheduler`。私有调用使用当前登录账号的 VOS access token，应用可由 VOS 登录桥接或 fastpath 获取。公开模型始终接受不带 Key、有效 Key 或任意占位 Key。私有模型接受有权限的 VOS token、个人 Key 或对应模型专用 Key。上游 DeepSeek Key 只由网关用于访问上游。

```bash
GATEWAY=http://v-scheduler:8080
MODEL=api.deepseek.com/deepseek-flash
BODY='{"model":"'$MODEL'","messages":[{"role":"user","content":"Say hello."}],"max_tokens":128}'

# Private, as the owner or a VOS administrator
curl -fsS "$GATEWAY/v1/chat/completions" -H "Authorization: Bearer $VOS_TOKEN" -H 'Content-Type: application/json' -d "$BODY"
curl -fsS "$GATEWAY/v1/messages" -H "x-api-key: $VOS_TOKEN" -H 'anthropic-version: 2023-06-01' -H 'Content-Type: application/json' -d "$BODY"

# Public, with optional gateway authentication
curl -fsS "$GATEWAY/v1/chat/completions" -H 'Content-Type: application/json' -d "$BODY"
curl -fsS "$GATEWAY/v1/messages" -H 'anthropic-version: 2023-06-01' -H 'Content-Type: application/json' -d "$BODY"
```

### 计算节点注册与资源查询

下列接口属于调度 API，容器直连 `http://v-scheduler:38120/api/v1`，或通过网关 `http://v-scheduler:8080/scheduler/api/v1`。安装的 VOS App 负责启动受控组件、保管凭据与定时采样。

| 接口 | 凭据和数据 |
|---|---|
| `POST /enrollments` | 管理员提交 `node_id` 并签发一次性邀请 |
| `POST /workers/register` | 邀请 Bearer，提交 `protocol_version:1`、`node_id`、`display_name`、`instance_id`、`boot_id`、`session_id`、本地生成的 `worker_token` |
| `POST /nodes/{id}/approve` | 管理员按当前版本批准容量、驻留基线和安全保留 |
| `POST /workers/{id}/executors` | 该节点 worker Bearer，提交 `{"executors":[...]}`，其中 `resources` 为单次计算预算，`upstream_urls` 为可达的推理地址；管理员通过 `POST /executors/{id}` 审核启用 |
| `POST /workers/{id}/heartbeat` | 该节点 worker Bearer，提交 `session_id` 和含 `observed_at` 的实际采样 `report` |
| `GET /workers/{id}/resources` | 该节点 worker Bearer 或管理员。返回 `capacities`、`resident_baseline`、`reserved`、`remaining_budget`、`effective_safety_reserve` 和新鲜的 `report` |

`remaining_budget` 是批准容量扣除驻留基线和未释放预约的余额。实测余量看 `report.memory_available_mib` 和独立显存的 `report.gpus[].free_mib`；统一内存共用主机内存。遥测失效时 `telemetry_fresh=false` 且 `report=null`。实际准入还检查安全保留、节点状态及排队顺序。模型可发现性通过单独的网关模型注册接口设置。完整请求样例见应用内「API 文档 → 应用接入」。

<a id="managed-inference"></a>
## 一个推理实例的完整接入流程

模型仓库中的「推理服务」（原 ModelHub 功能）、网关模型目录和 Scheduler 资源授权共同描述同一个实例。接入应用应在自己的 VOS App 启动与健康管理流程中维护这三部分，用稳定的实例 ID 关联它们；最终用户通过 VOS 安装应用，不需要 SSH 或逐台安装 Agent。

| 同一实例的记录 | 入口与职责 | 成功代表什么 |
|---|---|---|
| 推理服务卡片 | 模型仓库 `POST /inference-services/register`，保存健康、模型列表、运行状态和可选装卸模型契约 | 可以查看或管理该服务；不会自动加入网关模型目录，也不会创建许可 |
| 可调用模型 | 网关 `POST /api/v1/registrations`，维护 owner、public/private、原生模型与接口、租约 | 模型进入该身份可见的目录；仍需实际健康和调度批准 |
| 执行权限与预算 | Scheduler 批准实际节点、executor、服务身份，并配置网关逐模型策略，或完成应用专用自动绑定 | 请求可按批准的输入、资源和停止契约取得 permit/task；不保证任何时刻都有空闲资源 |

### 1. 准备实例、身份和模型文件

以下沿用本文 vLLM 示例：稳定实例 ID 为 `vllm-node-a-1`，网关 upstream ID 为 `registered-vllm-node-a-1`，原生模型 ID 为 `demo-chat`，客户端调用名为 `registered/demo-chat`。卡片、网关注册和执行器中的地址必须指向同一个实际实例；模型仓库的元数据不授予网关 owner 或 Scheduler 权限。

模型从安装时指定的公共目录读取，使用[共享模型目录](#shared-models)中的导出路径。权重下载完成只证明文件就绪，不证明推理进程已加载、接口健康或资源获批。先核验服务版本、模型、最大输入、运行参数及实际节点，按[启用本实例调度](#scheduled-vllm)批准资源与输入范围。服务开始接受计算前须启用原生准入或限制计算入口；健康与列模型接口可以先开放。

### 2. 登记模型仓库的推理服务卡片

首选经过统一网关访问：设 `MODEL_HUB=$GATEWAY/model-hub/api/v1`，其中 `GATEWAY=http://v-scheduler:8080`（容器内）或 `http://<vos-host>:22888`（宿主机映射），使用网关接受的 VOS 用户身份。它与网关注册入口共享应用入口，但调用者仍须具备各接口要求的权限，不能使用 Scheduler submitter 令牌替代。下例 `GATEWAY_TOKEN` 使用获准管理的 VOS 用户令牌。

需要直连时，模型仓库内部入口为 `http://v-scheduler:6005/api/v1`，宿主机默认入口为 `http://<vos-host>:36005/api/v1`。这个独立管理监听器面向可信管理网络，不能把任意 Bearer 当成它已具备网关用户隔离的证明，也不要将管理端口直接暴露给不可信调用方。

为同一 vLLM 实例准备 `service.json`：

```json
{
  "service_id": "vllm-node-a-1",
  "name": "vLLM node A replica 1",
  "kind": "openai_compatible",
  "base_url": "http://compute-a.example:8000",
  "gateway_url": "http://compute-a.example:8000/v1",
  "api_contract": {
    "health_path": "/health",
    "models_path": "/v1/models"
  },
  "metadata": {"gateway_upstream_id": "registered-vllm-node-a-1"}
}
```

```bash
curl --fail-with-body "$MODEL_HUB/inference-services/register" \
  -H "Authorization: Bearer $GATEWAY_TOKEN" \
  -H 'Content-Type: application/json' --data-binary @service.json
curl --fail-with-body "$MODEL_HUB/inference-services/vllm-node-a-1" \
  -H "Authorization: Bearer $GATEWAY_TOKEN"
```

`base_url` 与契约路径拼接，因此这里使用服务根地址；下一节网关注册的 `base_url` 则包含 `/v1`。`gateway_url` 是服务元数据，不会触发网关注册。`metadata.gateway_upstream_id` 仅供关联查看，不参与鉴权或自动创建调度策略。卡片可在「模型仓库 → 推理服务」找到，也可通过 `GET /inference-services?include_builtin=true` 连同内置服务查看。

原生 Ollama 使用 `kind=ollama`，`base_url` 指向原生 API 根地址，自动补齐 `/api/version`、`/api/tags`、`/api/ps` 及装卸契约。OpenAI/custom 服务必须显式声明自身支持的 `api_contract`；普通 vLLM 没有通用的模型装卸 API，示例只登记健康和模型列表。不要为它填写虚构的 start/stop 路径。当前卡片探测和操作不提供网关上游 `api_key` 的自动注入；需要受保护管理 API 的服务，应由应用提供受控管理适配入口，不能把密钥拼进 URL 或 metadata。

### 3. 注册模型路由并启用调度

对同一实例继续执行下节的完整 `registration.json`、注册及心跳流程，再完成[逐模型 permit 策略](#scheduled-vllm)。一次接入由应用管理流程协调三部分；当前不存在把服务卡片、网关注册、执行器批准合为一次事务的 API，不能只登记卡片便宣称已调度。任一步失败时保留可诊断状态，停止对外宣告就绪并重试失败步骤；没有有效授权时禁止计算。

自带的三个 Ollama 已有卡片，网关直接使用 `v-scheduler/ollama-qa`、`v-scheduler/ollama-embedding`、`v-scheduler/ollama-rerank`，由内置绑定流程配置对应模型策略；无需重新扫描旧 ModelHub 的 Ollama 或重复登记为另一组上游。对 V-Voice、V-Sub 等专用绑定应用，继续使用其 discovery/校准/绑定契约，不另建一套通用 executor 重复预约。

### 4. 调用、装卸、取消与退出采用同一生命周期

- 普通模型调用方使用网关 `/v1/*` 和自己的调用身份；网关取得许可后再转发。同一次计算只预约一次，原生服务按许可核验契约复用该预约。
- 卡片的 `POST /inference-services/{id}/models/start`、`.../stop`，body 至少含 `model`，可含 `confirm_timeout_seconds`（0–60，默认 8）。内置 Ollama 的启动通过统一排队与资源准入链路预热，停止通过原生停止核验释放驻留预约；详见[驻留与自动卸载](#inference-queue-residency)。外部服务的卡片操作仍是管理代理，不会自动申请 Scheduler 许可；start 可能实际预热计算，必须由接入应用在原生管理入口实施准入，并将驻留权重纳入预算。不能用卡片按钮或直连端口绕过调度。
- 卡片上的 `healthy`、`running_state_observed`、操作返回的确认信息属于管理观测；它们不能代替具体 permit/task 的停止证明。只有计算执行端确认该执行停止后才释放资源；未知状态保留预约并对账。
- 应用保持网关注册心跳；服务卡片保存在共享注册表中，没有网关注册那样的 TTL。心跳丢失不会自动删除卡片，删除卡片也不会注销网关或停止进程。
- 正常退出先停止新请求分配（注销网关注册），再完成或取消在途任务，核验原生停止并释放许可，最后卸载模型/关闭服务。永久移除时再 `DELETE /inference-services/{id}` 删除卡片；暂时重启保留卡片，恢复后复用同一 ID 更新卡片与网关注册。停用 executor 前确认对应任务、许可均已结束。

验收必须同时证明：卡片可见且健康、调用者能发现正确模型、资源批准指向实际节点、直调与网关共用一次准入、取消后原生停止、重启后重新绑定/注册可恢复。仅看卡片绿色、注册 HTTP 200 或模型文件存在，不能判定接入完成。

<a id="calibrated-local-models"></a>
### 内置 Ollama 的实测小模型配置

模型仓库里的内置服务卡片、网关模型目录和逐模型执行器仍是同一实例的三个视图。内置卡片无需重复注册；新增模型可以使用已批准的独立执行器，不能把文件大小估算当成实测峰值，也不能直接调低系统安全余量。

192 测试节点的 CPU 配置已用同版本 Ollama、只读共享权重、真实外层许可和 CPU/RAM 硬限额测量，并将实测权重复制为本地固定标签；复制只增加 manifest 引用，不复制权重 blob。原始下载模型和其他模型的默认预算保持原样。

| 模型目录中的调用名 | 单次批准 RAM | 已批准运行边界 |
|---|---|---|
| `v-scheduler/ollama-qa/v-scheduler-lite-qa:qwen2.5-0.5b-q2-20261019` | 896 MiB | CPU 4.5 核、GPU 0、context 512、batch 128、输出最多 128 tokens |
| `v-scheduler/ollama-embedding/v-scheduler-lite-embedding:all-minilm-22m-20261019` | 512 MiB | CPU 4.5 核、GPU 0、context 512、batch 128、向量维度 384 |

两者请求体上限均为 16 KiB；网关补齐已批准的运行参数，超界请求在计算前拒绝。控制器保留正常事务预约、系统安全余量、取消后的原生停止核验及独立服务身份。内置 Ollama 卡片启动复用上述受控链路；外部服务的启动/停止管理代理不会因此自动取得这些许可。

HybRAG 从「已注册的 V-Scheduler 模型」选择这两个调用名，embedding 维度选择 384；在这个低内存配置中关闭额外重排、查询改写和后台摘要，使用 512 上下文与 128 输出 token。已有知识库和默认模型不被替换，重新建库时才选择新 embedding 维度。HybRAG 需使用支持动态 Scheduler 模型身份交接的已发布版本（0.1.73 起），不将服务密钥填入模型表单。

这些是针对该节点实测并批准的配置，不是所有机器通用的推荐预算。更换固定标签的权重、Ollama 镜像、并发数或运行参数前，应先停用该审批、确认在途计算停止，再重新测量和批准；不能让新权重沿用旧预算。应用开发者通过本应用既有管理 API 维护执行器、独立身份与受保护的逐模型绑定，终端用户继续通过 VOS 安装和界面使用。完整 RAG 验收须确认实际回答引用了新建测试文档，不能仅以文件就绪、目录可见或 HTTP 200 作为成功。

<a id="unified-lifecycle"></a>
## 节点、应用、预算与停止的统一生命周期

最终用户只安装 VOS App。节点采集、应用身份交接、执行器发现、心跳和停止适配由应用自身管理；不要求用户 SSH 登录或手工部署 Agent。已有 V-Voice、V-Sub、Music、Image 等自动绑定继续使用已验证的原契约。以下是新应用可启用的 `application-lifecycle-v1`，不是旧应用已经全部切换的声明。

### 1. 自动发现并核验预算

本机内置组件约每 2 秒向 `/workers/{node_id}/heartbeat` 上报节点会话和资源采样；12 秒无节点心跳、资源采样过期或节点排空时拒绝新执行。应用自己的心跳不能提交节点遥测。批准容量、驻留基线、安全保留、已有预约和实际余量共同参与准入，不能从模型文件大小或自报空闲内存直接授予预算。

应用安装后的可信管理流程按实际 profile、硬件、模型和运行设置匹配校准，自动交接独立服务身份及已批准 executor。已存在的管理 API 负责预算批准和修改：`POST /nodes/{id}`、`POST /executors/{id}` 使用当前 version，不能在仍有未停止执行时缩减或撤销。普通调用者不能自批资源；未匹配校准的组合保持未就绪。外部 ModelInfer 节点仍须通过所属 VOS App 的执行、停止和恢复验证，监控可见不代表可以执行。

### 优先级、协作抢占与管理员强制尝试

`POST /tasks` 和 `POST /permits` 都接受可选的 `scheduling`；未传时保持旧请求语义，默认不允许抢占，也不允许被抢占。

```json
{
  "scheduling": {
    "priority": "high",
    "preemptible": false,
    "allow_preemption": true,
    "force_admission": false
  }
}
```

| 参数 | 含义与边界 |
|---|---|
| `priority` | `background`、`interactive`、`high`，分别为基础等级 0、1、2；等待每 30 秒加一级，同分按到达顺序，防止后台任务长期饥饿。 |
| `preemptible` | 当前执行允许被更高优先级请求停止。异步任务仅接受已批准 `retry_mode=idempotent` 且有剩余尝试次数的执行器；不支持重启的执行器在提交时明确拒绝。 |
| `allow_preemption` | 请求低优先级且显式允许被抢占的执行让出资源。只发停止意图，不直接释放预约；旧执行和权重确认退出后才运行新执行。 |
| `force_admission` | 默认关闭。管理员显式尝试较低的软余量，不改变模型预算、已占用资源、硬件容量、独立身份、节点新鲜度或停止证明；至少保留 1 GiB 主机内存及独立显存硬余量。仍可能返回资源不足。 |

网关 `/v1/*` 对应使用 `X-VScheduler-Priority`、`X-VScheduler-Preemptible`、`X-VScheduler-Allow-Preemption`、`X-VScheduler-Force-Admission`，布尔头只接受 `true` / `false`。建议同时设置 `X-VScheduler-Queue-Wait-Seconds: 120` 和唯一 `X-VScheduler-Request-ID`，总超时覆盖排队、冷加载和推理。试聊中也可选择优先级、双向抢占意图及管理员强制尝试。

强制尝试由控制器再次核验管理员身份：普通应用服务身份仍用于任务归属，额外以 `X-VScheduler-Admin-Authorization: Bearer <VOS 管理员 token>` 提交当前管理员身份；网关使用已核验的当前管理员登录身份交接。该身份只在当前请求传递，不写入任务、执行日志或重启回放；缺少/失效身份会拒绝强制请求。普通应用不能凭 `force_admission: true` 自行提升权限，成功的强制申请有独立审计记录。

仅向具有可核验原生停止协议且接收端心跳正常的执行器发送抢占命令；其余执行继续排队等待，不把允许抢占等同于强杀或跳过停止证明。

高优先级**排队任务**可以先于低优先级进入执行；**运行任务**只有双边显式同意才会协作停止。Image Studio 声明 `preemption_modes: ["restart"]` 后，旧 sd-cli 退出且预约释放，任务回到队列，使用新 attempt/fence 从头重跑，最多受已批准尝试次数限制。若旧执行已完成成功则保留成功，不重复生成；用户主动取消优先于重排。没有声明断点能力时不称作暂停续跑。V-Voice、V-Sub、Desensitize 的同步执行被抢占后不会重放原始请求，调用方收到中断/失败后自行决定是否重新提交。

各 App 的调用方式：V-Voice、V-Sub、Desensitize 接受上述请求头并通过私有身份转交给控制器；Image Studio 的图像/视频生成 JSON 接受上述 `scheduling` 对象，参数随原生任务持久化，管理员身份不持久化。队列视图与任务详情显示优先级、是否允许停止重排及抢占原因。跨应用调用继续只预约实际执行端的一份预算，不能同时重新申请第二份外层许可。

统一内存节点可以经管理员节点配置明确设置 `safety_reserve.memory_mib: 1024`；这只针对该节点的一份主机/CUDA 共享内存池。未配置时保留原自动安全余量，独立显存节点保持原策略。准入条件仍是「实际可用内存 ≥ 未兑现预约 + 本次实测预算 + 生效安全保留」，不是余量有 1 GiB 就运行任意模型。192 的 SD-Turbo 使用本机校准的 Q4 / `max_vram=2` 低内存参数，原共享权重不变；232 使用独立校准的 FP16 与显存预算，不套用另一台的结果。

### 2. 应用登记与定时心跳

以下路径都属于调度命名空间。容器直连根为 `http://v-scheduler:38120/api/v1`，经过统一网关为 `http://v-scheduler:8080/scheduler/api/v1`；宿主机默认分别为 `http://<vos-host>:38120/api/v1` 和 `http://<vos-host>:22888/scheduler/api/v1`。旧别名只供兼容，详见上方端口表。

| 方法与相对路径 | 身份与行为 |
|---|---|
| `GET /integrations` | 应用仅看自己，管理员可看全部；包含 revision、应用心跳、执行器批准预算、节点容量/保留/新鲜度及未释放执行 |
| `POST /integrations` | 应用独立服务身份引用已批准 executor；不接受自报预算、任意控制 URL 或其他应用 ID |
| `DELETE /integrations` | 应用退出前注销生命周期；有未结束执行或停止请求则拒绝，幂等重试 |
| `POST /integrations/heartbeat` | 应用发送当前 revision，响应给出下次间隔和待处理停止命令 |
| `POST /permits/{id}/stop` | 许可拥有者或管理员请求停止，不立即释放资源 |
| `POST /permits/{id}/stopped` | 注册的原生执行端提交匹配的停止回执，核验后释放该许可 |

首次登记请求：

```json
{"protocol_version":1,"revision":0,"executors":["approved-executor-id"],"stop_protocol":"permit-native-exit-v1"}
```

响应含 `app_id`、`revision`、`heartbeat_after_seconds=5`、`stale_after_seconds=20` 和 `budget_granted=false`。应用将 revision 与原执行状态私有持久化；按返回间隔发送 `{"revision":1}`，不能把当前常量当成永远固定的协议。超过 20 秒无应用心跳暂停这些执行器的新准入；心跳恢复、批准定义仍匹配后自动恢复。不会因过期释放已有预约或自动重放执行。

同内容、当前 revision 的重复登记不推进版本。版本冲突先 GET 自己的状态，再决定是否重登记；变更执行器集合时有活动任务、未释放许可或待停止请求会返回 409。一个执行器只由一个应用生命周期身份接收停止命令。身份轮换仍由原可信绑定流程负责，不向浏览器下发私有凭据。

模型服务卡片和 `/api/v1/registrations` 路由注册仍使用同一实例 ID 与明确映射，按前节流程完成。应用生命周期心跳、路由租约心跳、节点采样各有职责，不能互相替代。生命周期登记不会隐式创建卡片、放开模型可见性或批准任意远端 URL。

### 3. 调用、停止与资源释放

计算继续使用既有 permit 验票或持久 task，确保同一次计算只预约一次。请求 `POST /permits/{id}/stop` 后，响应 `state=stop_requested`、`resources_released=false`；许可不再允许续租或再次验票。已开始的计算由所属应用停止，不由 Scheduler 杀任意宿主进程。

应用在 heartbeat 响应的 `stop_requests` 中取得 `{permit_id, executor_id, node_id, model_id, execution_id, nonce, action:"cancel-and-unload"}`。未确认的命令重复投递且 nonce 不变；应用须以 permit + execution_id 幂等处理，核对自己的持久执行句柄，取消原生计算并卸载对应权重。不得终止同名的另一次新执行。`execution_id=null` 表示还未原子认领，应用取消本地待启动记录并确认没有执行后以 null 回执；停止命令之后的迟到认领会被拒绝。执行端自己的租约 watchdog 仍须独立工作。

原生退出屏障和权重卸载均确认后，用执行端服务身份向 `/permits/{id}/stopped` 回报：

```json
{"nonce":"heartbeat-command-nonce","execution_id":"original-native-execution-id","execution_token":"original-private-execution-token","native_exit_barrier":true,"model_unloaded":true,"evidence":"native process exited; model weights unloaded"}
```

凭据仅来自该执行原有的许可交接，不能从列表接口获取。控制器核对已注册接收者、执行器授权、nonce、已认领 execution_id 和原 execution_token 哈希。缺项、错误回执或仅取消输出而未卸载权重都不释放预算。成功回执可幂等重试；停止命令与确认记录持久化，服务重启后仍可继续核验。心跳丢失、HTTP 成功、空运行列表或租约到期均不构成停止证明。

异步应用沿用 `POST /tasks/{id}/cancel`，经原 executor 的 `inspect/cancel` 和 attempt/fence 停止报告完成核验；不能把 task 取消伪装为另一个同步 permit 的停止。内置 Ollama 继续使用已有原生停止证明与驻留管理，无需重新登记这套应用协议。

`STOP_ADAPTER_NOT_REGISTERED` 表示该执行尚无唯一已注册的停止适配，不能显示为已停；`STOP_REQUESTED` 表示当前执行已要求退出；`STOP_PROOF_MISMATCH` 表示回执与执行不匹配；`APPLICATION_HEARTBEAT_STALE` 暂停新执行；`EXECUTOR_APPROVAL_CHANGED` 要求重新匹配批准并登记。界面「节点管理 → 应用统一接入」汇总这些节点、预算和应用状态，并提供已接入执行的停止入口。

### 已适配的执行应用

V-Voice（含配乐）、V-Sub、Desensitize 与 Image Studio 在 VOS 启动及可信绑定完成后自动登记、心跳，无需手工录入身份或部署 Agent。控制器仅在应用 discovery 声明 `lifecycle_protocol_version=1` 时交接该协议，旧版仍沿用原绑定。V-ChatCut、HybRAG 等调用方沿用统一网关或任务接口，由实际执行端登记，调用方不重复申报同一份算力预算。

- V-Voice：停止当前请求；原生子进程退出或阻塞调用返回、缓存卸载后确认。
- V-Sub：Root broker 将停止传给私有 worker，等待原生子进程退出后确认。
- Desensitize：阻止后续计算，等待当前 ONNX 调用返回并卸载，不能强杀线程后直接释放。
- Image Studio 和 V-Voice 异步创作：使用 `/tasks/{id}/cancel`，沿用 attempt/fence 与原生退出核验；统一接入页面也显示这些任务。

应用心跳返回 `executions`（`permit_id`、`executor_id`、`execution_id`、`state`）及 `complete_execution_snapshot`。快照最多 256 项，截断时完整标记为 false；仅完整快照可用于清理本地已确认退出且已释放的回执。响应不包含执行令牌。停止证明保存在应用私有持久卷，绑定原 execution/token/nonce；重启后可重试已确认回执，不能推定未知执行已经停止。

<a id="vllm-registration"></a>
## vLLM 主动注册与生命周期

下文网关根地址为 `http://<vos-host>:22888`，调度根地址为它的 `/scheduler/api/v1`。VOS 容器内分别使用 `http://v-scheduler:8080` 和 `http://v-scheduler:38120/api/v1`。跨不可信网络使用已验证证书的 HTTPS 入口；不要用 `curl -k`。

设 `GATEWAY=http://<vos-host>:22888`、`SCHEDULER=$GATEWAY/scheduler/api/v1`。注册脚本使用自己的 VOS 身份或管理员批准的网关 Key。`GATEWAY_TOKEN` 与调度器服务令牌是不同凭据；不要把服务凭据交给浏览器。示例变量通过受保护的运行环境注入，JSON 文件设为 `0600`。`base_url` 必须是**网关容器可达**的 vLLM OpenAI API 根地址，通常包含 `/v1`；不能填远端机器自己的 `127.0.0.1`。

准备 `registration.json`（将 URL 和模型名替换为真实值）：

```json
{
  "service_id": "vllm-node-a-1",
  "name": "vLLM node A replica 1",
  "base_url": "http://compute-a.example:8000/v1",
  "protocol": "chat_completions",
  "visibility": "private",
  "model": "demo-chat",
  "model_kind": "chat",
  "endpoints": ["chat/completions"],
  "capabilities": ["chat"],
  "ttl_seconds": 90
}
```

```bash
curl --fail-with-body "$GATEWAY/api/v1/registrations" \
  -H "Authorization: Bearer $GATEWAY_TOKEN" \
  -H 'Content-Type: application/json' --data-binary @registration.json
```

若模型服务本身启用 API Key，在受保护的注册 JSON 中增加 `api_key`；它是上游凭据，与网关调用者的 Bearer 不同，不得提交到仓库。

注册由 VOS App 的启动/健康管理流程实现，vLLM 本体不会自行注册。先确认上游能实际提供模型，注册成功后才开始心跳。

这是显式单模型注册，不探测 `/models`，成功也不证明模型就绪。需要自动读取模型列表时删除 `model`，由注册流程探测 `base_url/models`；仍应声明真实支持的 endpoints。Embedding 实例使用 `model_kind=embedding`、`endpoints=["embeddings"]` 和 `capabilities=["embedding"]`。不要为不支持的接口注册能力。

自动探测多个模型时，可用 `model_endpoints`、`model_capabilities` 按原生模型 ID 覆盖各模型的接口和能力；也支持用 `models` 显式登记多个模型。只为真实支持工具调用的模型声明 `tools`。字段定义见[注册 API](../api/router-openapi-zh-CN.json)。

`visibility` 可选 `private` 或 `public`：private 只向所属身份与管理员提供模型；public 使模型按网关账户策略对其他用户可见。可见性不改变后续调度审批。仅把 `visibility` 改为 public 不会获得资源权限。

返回的 upstream ID 是 `registered-vllm-node-a-1`。控制面 `GET /api/v1/models` 返回每个模型的 `qualified`，本例为 `registered/demo-chat`；私有模型仅对所属身份与管理员可见。不同副本使用不同 `service_id`；相同模型可能有多个候选副本，因此**每个副本都要批准其真实节点与预算**。逐模型策略键使用 `registered-vllm-node-a-1/demo-chat`，不使用客户端的 `registered/demo-chat`。

注册响应包含 `heartbeat_after_seconds`，按返回间隔续期；90 秒租约通常为每 30 秒一次。注册成功返回后再开始心跳：

```bash
curl --fail-with-body -X POST \
  "$GATEWAY/api/v1/registrations/registered-vllm-node-a-1/heartbeat" \
  -H "Authorization: Bearer $GATEWAY_TOKEN" \
  -H 'Content-Type: application/json' -d '{"ttl_seconds":90}'
```

健康检查失败时停止心跳，让租约退出新请求分配；恢复后重新检查模型并完整注册。不同存活副本使用不同稳定 `service_id`，同一副本重启复用原 ID。其他 owner 尝试接管会收到 409。

TTL 支持 30–3600 秒，默认 90 秒。心跳返回 404 时重新执行注册；网关重启或租约过期均可能需要重新注册。心跳不刷新模型列表，模型变化时重新注册。注册循环应保留所选调度策略，避免后续重注册丢失管理员批准的外部资源声明。退出时可 `DELETE /api/v1/registrations/registered-vllm-node-a-1`，退出新请求分配，已开始请求继续完成。401 时修复或刷新身份；注册 409 时修正 owner 或 ID；网络错误与 5xx 使用有上限的退避重试，不能去掉鉴权重试。

<a id="scheduled-vllm"></a>
## 让 Scheduler 调度该推理实例

以下是应用开发者的受控集成协议；本机复用内置组件。ModelInfer 远端控制未验证时不能据此手工激活真实计算节点，最终用户不需要安装 Agent。管理员将下列 executor 合并进控制器 `/config/controller.json` 的 `executors`，保留原有条目。数字仅用于展示字段，必须用该硬件、模型和最大输入的实测峰值替换：

```json
{
  "id": "v-router.vllm-a.infer",
  "contract_version": "1",
  "task_type": "model.infer",
  "node_id": "compute-a",
  "app_id": "v-router",
  "resources": {
    "cpu_millicores": 1000, "memory_mib": 2048,
    "gpu_slots": 1, "gpu_memory_mib": 2048
  },
  "upstream_urls": ["http://compute-a.example:8000/v1"]
}
```

`app_id` 必须匹配实际申请许可的 submitter 身份；示例为 `v-router`。`permit_executors` 只授予执行端核验许可的权限，不能让另一个应用申请该执行器的许可。每个集成使用自己的服务身份及执行器，不借用内置 Ollama 的身份。`upstream_urls` 与注册的实际 base URL 必须匹配。模型权重、KV cache 等常驻分配写入节点 `resident_baseline`；executor 写单次允许计算的增量峰值。系统余量写入 `safety_reserve`。不要只按模型文件大小估显存。

除应用安装时的配置外，受控接入也可由管理员通过 `POST /api/v1/executors/{id}` 创建专属执行器，body 为 `{"version":0,"enabled":true,"definition":<上面的完整执行器定义>}`。该路径属于调度 API base，需管理员身份；新 ID 使用版本 0，后续修改携带返回版本。节点及执行器必须空闲；收到冲突时先查明已有执行，不通过重启或强制释放绕过。实际应用接入由其 VOS App 的管理流程完成，用户无需 SSH 或手工部署 Agent。停用时使用当前版本与同一完整定义提交 `enabled:false`；确认测试许可全部释放后再撤销本次服务身份。

在网关 `/data/scheduler.local.json` 的 `models` 中合并：

```json
{
  "registered-vllm-node-a-1/demo-chat": {
    "mode": "permit",
    "executor_id": "v-router.vllm-a.infer",
    "completion": "synchronous",
    "max_input_bytes": 1048576,
    "limits": {"max_tokens": 512, "n": 1}
  }
}
```

完整文件还需 `url`、网关专属 `token`、`require_model_policy: true`，参照 [scheduler.example.json](../config/scheduler.example.json)。只批准运行端实际强制执行的参数，并覆盖默认值、最大输入与上下文的峰值。通用配置在进程启动时读取，变更后需按维护窗口重启**对应 controller / gateway 应用服务**；这不是重启宿主机或 Docker。V-Voice 专用自动绑定的热更新不代表通用 vLLM 配置也会热更新。

调用仍使用统一入口与自己的用户凭据：

```bash
curl --fail-with-body "$GATEWAY/v1/chat/completions" \
  -H "Authorization: Bearer $GATEWAY_TOKEN" \
  -H 'Content-Type: application/json' \
  -d '{"model":"registered/demo-chat","messages":[{"role":"user","content":"Hello"}],"max_tokens":512,"n":1}'
```

网关申请 permit、续租并转发；完整同步/SSE 终态后提供停止证据再释放。资源不足返回 429，模型未批准或控制器不可用返回 503；不会改为直连。断开、超时或停止未知时可能保留 suspect 预约，须核验真实运行后处理。统一包自带 Ollama 已支持原生停止屏障与自动释放；通用 vLLM 不自动继承这项证明，不能仅凭断连或空闲时间释放其未知执行预约。

**原生 vLLM 模型 API 不等于 Scheduler executor 适配器。** 本接法先提供网关侧准入；若还要保证所有直连入口、断连停止和租约失效后的执行约束，必须限制绕过入口，并由服务包装层实现许可核验、幂等 execution_id、硬限额和停止机制。许可头与 `/permits/{id}/verify` 见[网关资源准入](resource-scheduling.md#同步执行端交接)。不要将普通 vLLM 标为 `delegated`；它没有因此创建持久 Scheduler task，也不会自动获得 start/inspect/cancel。仅注册 vLLM URL 不能实现模型自动装卸、任务迁移或抢占。注册接口即使接受 `scheduler.mode=permit`，也不能替代严格模式的逐模型策略、有效服务凭据和实际节点批准。

<a id="external-vllm"></a>
## 只路由外部独立资源

管理员确认它属于独立的外部资源后，在本指南的完整注册 JSON 中加入：

```json
{
  "scheduler": {"mode": "cloud"}
}
```

这是要合并的字段，不能单独作为注册请求。使用管理员网关身份重注册完整实例；普通身份提交 `scheduler` 字段返回 403。服务运行期的重注册也必须保留这份批准（应由受控管理员注册代理持有管理员身份，不要把它发给模型用户）。服务端把批准绑定到本次 `base_url`，客户端无需伪造 `upstream_url`。

此分支在加载本地调度配置前放行，不创建本地 permit，即使调度控制器暂不可用也可路由。网关用户鉴权、私有模型可见性和上游 API Key 仍有效。地址变化需要重新批准；重定向离开批准地址不能继承批准。私网地址也需明确的这项管理员声明，不能仅改成 cloud 类型就假定豁免。

若希望完全自行管理且不使用统一模型目录，直接访问原服务即可，不需要关闭统一应用的 `V_ROUTER_SCHEDULER_REQUIRED`。这个全局开关不能作为单个实例的豁免方式。

<a id="application-contract"></a>
## 先确认计算发生在哪里

| 调用链路 | 应由谁取得调度授权 | 当前可用接法 |
|---|---|---|
| 应用 A → A 的本地模型 | A | A 持久提交 `POST /tasks`，由批准的 executor 执行；同步模型可由接入网关申请 `POST /permits`。 |
| 应用 B → V-Router → A 的本地模型 | V-Router 与 A 按同一次计算交接 | 同步转发由 V-Router 申请 permit；A 的异步执行由 A 提交 task，V-Router 的桥接 permit 经核验后移交。 |
| 应用 B → A 的模型 API → A 的本地模型 | A | 与 A 自己发起的任务走同一个提交、执行及停止流程。调用者身份只决定业务授权，不绕过调度。 |
| A 或 B 调用真正的外部云端模型 | 外部供应商 | 可以不经过 V-Scheduler；即使调用链经过它，也不占本地 CPU/GPU 预约。V-Router 仍须鉴权和路由。 |
| 模型在另一台已纳管节点上运行 | 实际执行节点对应的 Scheduler 资源池 | 先纳管该节点和 executor，再按其真实位置申请 permit 或提交 task。远端 URL 不自动等于云端。 |

**同一次实际计算只占一次预算。** 不允许 V-Router 和 A 各自独立预约完整 GPU。同步转发由网关持有 permit；异步创建先由网关持桥接 permit，确认 A 的持久任务及批准的 executor 后才经 `/permits/{id}/delegate` 移交。执行中再嵌套调用模型时，经 `/delegations/verify` 核验父任务及预算。仅给上游写 `delegated` 不构成交接证据；未适配交接的执行入口须先完成适配。

## 接入一个本地异步应用

1. 在 A 保留原有创建、查询、取消和输出 API；给每个业务任务生成稳定 `app_task_id`，先把任务及待提交请求写入持久 outbox。重复网络请求继续使用同一个 `Idempotency-Key`，不能以新键重试同一次计算。
2. 管理员在目标节点核验 Agent、模型文件、实际峰值和驻留占用，批准 `executor_id`、`contract_version`、`task_type`、固定 CPU/RAM/GPU 模板及允许的服务身份。跨节点执行还须验证模型、输入与输出在该节点可达。
3. A 用自己的 submitter 令牌调用 `GET /executors` 核验可用契约，再调用 `POST /tasks`。当前 MVP 的任务 body 使用 `protocol_version`、`app_task_id`、`executor`、`parameters`、`inputs: []`；不要发送尚未实现的 artifact 或任意宿主路径。任务受理后保存 Scheduler `task_id`，以 `GET /tasks/{id}` 或 `/events` 跟踪。查询失败时保留原业务任务并重试查询/提交，不直接启动模型。
4. 执行端实现幂等 `start/inspect/cancel`、持久执行句柄、fence 检查和租约到期停止；Agent 收到重复命令须返回同一执行，不启动第二个进程。结果先由 A 写在其私有目录；只有当前 attempt 终态成功后向业务用户公布。
5. 用户取消时 A 请求 `POST /tasks/{id}/cancel`，执行端确认进程停止后才能释放预约或删除输出。执行是否停止未知时资源保持 suspect，不能靠 HTTP 断开或租约过期推断 GPU 已空闲。

Image Studio 的原生图片任务是上述流程的参考实现：用户仍经其 `/api/v1/generate` 创建工作，Image Studio 保存 job/outbox，Scheduler 调度其本地 executor，Image Studio 管理输出。经 V-Router 调用同一个原生模型时，须使用上述桥接移交；Image Studio 自己调用远程云端模型没有本地 GPU 预约。不同应用可复用协议与验收条件，不能复用 Image Studio 的业务文件或凭据。

## 接入一个同步或流式模型

将模型登记到 V-Router，按 `upstreamID/nativeModelID` 在私有 `scheduler.local.json` 中批准模型、真实计算地址、`executor_id`、输入和输出限制。V-Router 在转发前以受限服务身份调用 `POST /permits`，运行中续租，完整终态响应后提供停止证据并释放。资源忙返回 429，配置缺失或 Scheduler 不可用返回 503；不得在错误时直连执行端。客户端断开、续租失败或停止状态不明时保留 suspect，待执行端核验。WebSocket 还需明确执行端在停止后正常关闭的契约。

A 若同时提供直接调用和 V-Router 调用的同步入口，必须让两条入口使用同一授权和交接契约；不能让 A 在网关已预约时再次独立申请完整预算。V-Router 为同步 permit 或 delegated 子许可绑定随机 execution_token，通过私有头交给后端；后端用自己的 submitter 身份调用 `POST /permits/{id}/verify` 原子认领，核验模型、真实地址、执行器和租约。后端只获明确的 permit_executors 核验权限，不获网关许可的续租/释放权。后续核验保持相同 execution_id；重复认领、错误绑定、过期许可和已终止父任务均不能启动新计算。详见[接入标准](integration-standard.md)。新协议仍须逐应用实测，不能仅凭入口已注册就宣称安全。

## 安装、权限与逐节点验收

V-Voice 已提供同一 VOS 内的专用授权接收端。统一应用可自动交接独立服务身份、
执行器及网关同步验票权限，省去用户手工分发令牌；仍只允许已校准且就绪的模型。
流程、校准清单、持久 revision 与凭据轮换见 [V-Voice 主动接入](v-voice-auto-binding.md)。 V-Voice 0.0.27 已退役四个 PyTorch 原生模型；控制器从新版声明中移除它们的绑定和网关策略，保留 ONNX、声纹与 audio.cpp GGUF 的独立审批，不能把目录保留视为全部模型已获准运行。

V-Voice 已验证版本的 Python 直调在准入响应丢失后，可按[未认领许可恢复规则](v-voice-auto-binding.md#准入响应丢失时的未认领许可恢复)自动回收过期且从未认领的预约。此规则不适用于 Router 的其他推理路径，也不把租约到期当成已启动计算的停止证明。

- VOS 包依赖只检查应用安装及运行，不提供 Scheduler URL、令牌、节点容量或执行器。服务令牌放在 A 或 V-Router 的私有数据目录，权限 `0600`；浏览器与普通用户不能持有它。为不同应用绑定各自 `app_id` 和允许的 executor。
- 对每个节点分别验证：真实模型完成一项任务、重复提交仅执行一次、忙碌/过期遥测/排空时请求不能到达执行端、取消后有停止证据、断连与重启后资源状态正确。云端请求不产生本地 permit。检查实际执行节点，而非仅看另一个节点的成功结果。
- 当前实现的精确字段和能力以 [`GET /discovery`、公开 API 与接入标准](integration-standard.md)和 [OpenAPI](../api/openapi-v1.json)为准；V-Router 的具体配置和桥接协议见[网关资源准入参考](resource-scheduling.md)。

<a id="shared-models"></a>
## 模型仓库与共享目录

安装 V-Scheduler 时继续选择原 Model Hub 的结构化公共目录，保留 `MODEL_HUB_SHARED_MODELS_PATH` 的公共目录引用及 `[com.ictrek.model.storage]` 用途提示。仓库管理和三个 Ollama 在各自容器内挂载为 `/data`；其他应用按自己的只读挂载点解析 `export/hf/.../current` 或 `export/ms/.../current`，不能直接照抄另一个容器的绝对路径。

模型安装、选定权重文件下载、追加文件、更新、导入、别名和引用管理见[模型管理 API](model-management.md)及[选中文件下载示例](file-download-api.md)。管理模型文件不代表已加载模型或已授予执行预算。内置 Ollama 在统一网关直接发布 `v-scheduler/ollama-qa/<native-model>`、`v-scheduler/ollama-embedding/<native-model>`、`v-scheduler/ollama-rerank/<native-model>`；调用者使用目录实际返回的模型 ID，不重复向旧 Model Hub 注册同一实例。

<a id="remote-nodes"></a>
## 通过 VOS App 管理外部节点

用户只通过 VOS 安装和管理应用。统一应用自动读取已安装 ModelInfer 的远端节点清单与现有监控，不要求登录远端机器或运行第二套 Agent。页面提供“预算规划”和所属应用管理入口；规划不会授予执行权限，也不会改变已有推理部署。

多机 vLLM 的真实执行、停止与故障恢复契约尚待 VOS App 管理适配器验证。已预留来源规划与控制接口；控制请求当前返回 501，并保持不可调度。待管理链路恢复后由应用实现方验证，用户不承担手工部署工作。详情见[节点管理](node-management.md)。

底层 `model.infer` 的主节点和 `placements` 协议可原子预约多个独立资源池，已用隔离协议环境验证；这不等于已接管 ModelInfer 的多机推理。观察节点不能作为执行器位置，未经验证不能把它们伪装成已纳管资源。

## 在外部节点执行异步业务任务

本节仅面向业务 App 的集成开发；远端 VOS 管理适配器完成验证后才能启用，不是用户安装流程。中心增加业务 submitter 和它所属的 executor（`task_type` 使用真实业务类型），executor 绑定 `node_id=compute-a`；节点 Agent 的 `executors` 增加同 ID 的 `{id,url,health_url,token}` 适配器。URL 指向实现当前 start/inspect/cancel、持久句柄、fence、租约 watchdog 与停止证据的业务服务，**不能填写 vLLM `/v1` 作为这种适配器地址**。完整字段示例见 [controller](../config/controller.example.json) 与 [Agent](../config/agent.example.json)。

业务应用先持久保存自己的任务和待提交记录，再用自己的 submitter 令牌提交 `POST /tasks`，携带稳定 `Idempotency-Key`。当前 body 使用 `protocol_version`、`app_task_id`、`executor`、`parameters` 与空 `inputs: []`；参数格式由批准的业务 executor 定义。按[当前接入契约](integration-standard.md#当前-mvp-接入范围)查询、取消与跟踪状态。模型和输入必须预先在实际节点可达；当前没有跨节点模型/文件复制、任意远程命令或多 GPU 设备级调度。原生同步 permit 不会自动变成这个异步队列。

<a id="acceptance"></a>
## 上线验收

逐实例检查目录及可见性，真实请求成功且 permit 指向正确节点；资源不足、陈旧心跳和排空时不能到达模型执行端；正常终态释放、断连未知保持预约；重注册和 Agent 重启不重复启动计算。对外部独立资源策略，验证同一用户仍可路由且不产生本地 permit。资源页显示只能证明观测，不能替代真实模型、停止和故障恢复验收。

本页是接入操作说明，不会自动改变任何已安装设备的节点、预算、凭据或策略。

## 运行状态与错误处理

配置优先级、各类凭据边界及机器可读错误字段见[统一配置、身份与错误契约](api-contract.md)。统一模型仓库代理使用网关登录身份；原生模型管理端口仍为原 Model Hub 的受信任内网契约。

| 状态 | 含义与处理 |
|---|---|
| 注册 2xx | 目录受理；显式单模型注册不证明服务就绪，更不证明已经取得计算许可 |
| 推理 429 | 当前资源忙；`WAIT_STOP_CONFIRMATION` 表示有执行仍待停止核验；稍后重试，不能换入口绕过 |
| 推理 503 | 缺少绑定、逐模型批准或调度不可用；修复配置，不能回退直连同一计算 |
| 401 / 403 | 检查调用身份与操作权限；可见性设置不授予管理员权限 |
| 心跳 404 | 租约已过期、服务重启或身份不匹配；核对健康与 owner 后完整重注册 |
| 取消或客户端断开 | 请求取消不等于已停止；确认原生退出后再释放，保留已返回的业务输出 |

带 reasoning 的模型可能先产生思考内容；输出预算不足时可以返回空正文和 `finish_reason=length`。验收应同时检查正文、reasoning、结束原因与 usage，不能只凭空正文判定路由丢失内容。

试聊的“停止”会取消当前请求。调用方不得在首个流式响应字节后释放许可；已确认停止的执行才能恢复预算。异步计算的同一份资源由 task/permit 交接，不能独立重复预约。

## 协议参考与历史说明

本页维护操作步骤；[OpenAPI](../api/openapi-v1.json)、[调度接入标准](integration-standard.md)、[网关资源准入](resource-scheduling.md)维护字段、权限及停止契约。已发布版本的具体部署与真实验证记录见[验证记录](validation.md)。旧 vLLM 和独立 V-Router 接入地址保留兼容入口，新的接入流程统一从本文开始。

## 启动与故障定位

模型调用前可查询 `GET http://v-scheduler:8080/readyz`（宿主机 `http://<vos-host>:22888/readyz`）。它不需要认证，不会加载模型，返回内置后端的首次发现与健康状态。`/healthz` 仅代表进程存活。`MODEL_CATALOG_INITIALIZING` 是尚在发现，`UPSTREAM_UNAVAILABLE` 是已探测后端不可用，404 才表示当前健康目录找不到模型；已就绪的其他模型仍可调用。

`SCHEDULER_ADMISSION_TIMEOUT` 是控制器准入响应超时，推理尚未发出；429 的 `WAIT_MEMORY_HEADROOM` / `WAIT_STOP_CONFIRMATION` 则是资源或原生停止核验条件。排查时保留 `code` 和 `request_id`，不要把这些错误都归为“模型不存在”，也不要因传输超时重放可能已开始的推理。

<a id="inference-queue-residency"></a>
## 推理排队、模型驻留与服务关联

普通应用继续请求 `http://v-scheduler:8080/v1/*`（宿主机默认 `http://<vos-host>:22888/v1/*`），不要为同一次网关推理额外申请一份许可。未指定排队等待时间时，已验证用户或应用调用启用驻留的内置 Ollama，默认最多等待 30 秒；其他情况保持立即准入或返回 429。需要明确禁止排队时设置 `X-VScheduler-Queue-Wait-Seconds: 0`。

需要等待资源的客户端应携带自身 VOS 用户身份或独立应用推理凭据，设置以下请求头；内网匿名请求不能查看、管理或加入身份隔离的等待队列：

```http
X-VScheduler-Queue-Wait-Seconds: 120
X-VScheduler-Priority: interactive
X-VScheduler-Request-ID: unique-request-uuid
```

等待范围为 1..300 秒；显式 `0` 表示不排队。省略时，已验证用户或应用调用自带 Ollama 且启用了驻留，会自动有界等待最多 30 秒，以协调并发请求和模型切换；关闭驻留、匿名调用和其他后端保持立即准入或拒绝。交互请求使用 `interactive`，后台批量请求使用 `background`。每等待 30 秒增加一级优先级，同级按到达顺序；原生后台任务也参与等待老化，不强制抢占已经运行的计算。队列最多 64 条、每个身份最多 8 条，同时仍受网关活动连接和输入缓冲上限约束。

- `GET http://v-scheduler:8080/api/v1/inference-queue`：查看请求 ID、模型、位置、等待时长和等待原因；普通用户/应用仅看自己的请求，管理员可看全部。
- `DELETE http://v-scheduler:8080/api/v1/inference-queue/<request-id>`：取消尚未执行的请求。`execution_started: false` 才表示确认取消了等待项；`null` 表示登记了取消意图，不能据此认定已运行计算停止。取消与 POST 到达顺序相反时，也会按身份保存有界取消标记。
- `QUEUE_TIMEOUT` / `QUEUE_CANCELLED`：本次排队请求没有开始推理；`QUEUE_FULL` 表示等待容量已满；`QUEUE_ID_IN_USE` 表示同 ID 仍在等待。请求 ID 是排队关联标识，不是跨完成记录的推理幂等键。

等待不占资源预约；只有排到后且真实准入成功才执行一次原始请求。队列不保存推理正文或凭据，也不会在进程重启后重放请求。客户端总超时应覆盖排队时间、模型冷加载和生成时间；网络断开后不要盲目重放未知执行结果。试聊默认等待 120 秒，显示队列位置，「停止」会同时取消等待并中断本次传输。

### 驻留与自动卸载

管理员在「模型仓库 → 模型接入状态」设置空闲保留时间，默认 60 秒，范围 0..600；`0` 恢复每次调用后卸载。设置保存在本实例的网关数据目录，升级/重启保留，不修改共享模型权重或原仓库注册表。

```sh
# These are gateway management endpoints, not port 6005 model download APIs.
# Host equivalent: BASE=http://<vos-host>:22888
BASE=http://v-scheduler:8080
curl -fsS "$BASE/api/v1/model-residency" -H "Authorization: Bearer $VOS_ADMIN_TOKEN"
curl -fsS -X PUT "$BASE/api/v1/model-residency" \
  -H "Authorization: Bearer $VOS_ADMIN_TOKEN" -H 'Content-Type: application/json' \
  -d '{"idle_seconds":60}'
```

内置三个 Ollama 按服务与模型保留多份空闲驻留许可，不并发复用同一许可。空闲时以固定原生 `/api/ps` 确认、向上取整且不超过原审批的实际模型内存保留预约；原生 `/metrics` 确认计算槽位归零后才归还 CPU/GPU 计算额度。再次调用时控制器在节点锁内核验身份、执行器、节点和原预算，原子恢复完整预算并轮换执行证明。另一模型等待计算额度时保留其驻留，内存/容量不足才逐个确认卸载最早空闲模型；空闲到期、更新、删除或手动停止仍须取得匹配模型和挑战值的停止证明。租约到期、超时或空的运行列表均不能冒充停止。

内置 Ollama 服务卡片的「启动模型」通过同一排队和资源准入链路预热，「停止模型」通过原生停止核验释放驻留预约。保留时间为 0 时，应先启用驻留再手动启动模型。默认不打开安装时的三个预热开关。管理员可在「权重管理 → 推理服务」修改各实例的自动预热策略。自动预热会先下载缺失权重；手动启动仍使用本地模型。外部推理后端继续使用已声明的管理接口，其驻留由外部运行时负责。

### 权重、服务、路由和调度状态

「模型仓库 → 模型接入状态」与管理员 API `GET http://v-scheduler:8080/api/v1/model-lifecycle` 展示同一关联结果。Ollama 使用精确模型名关联；HF/MS 与其他后端使用显式映射，不按名称相似度猜测：

```json
{
  "metadata": {
    "model_bindings": {
      "backend-served-model-name": "hf://org/repository"
    }
  }
}
```

该字段附在[完整接入流程](#managed-inference)的推理服务管理注册体中；界面的「关联仓库模型」和「后端实际模型名称」提供相同设置。服务卡片、网关注册和资源批准仍各有职责，但状态页会统一显示它们是否齐备：

| 状态码 | 含义与处理 |
|---|---|
| `NO_LINKED_GATEWAY_SERVICE` | 尚未关联服务；先登记服务及精确权重映射 |
| `GATEWAY_MODEL_NOT_DISCOVERED` | 服务已关联，网关尚无对应模型；检查网关注册、模型 ID、能力及可见范围 |
| `UPSTREAM_UNAVAILABLE` | 已知后端不可达；检查服务健康和网络 |
| `EXECUTION_NODE_UNAVAILABLE` | 执行节点、心跳或执行器健康尚未就绪 |
| `ROUTING_PAUSED` | 路由暂停；检查上游路由设置 |
| `WEIGHTS_NOT_READY` | 权重下载、导入或校验尚未完成 |
| `SCHEDULER_BINDING_PENDING` | 缺少对应调度绑定或模型策略；完成资源批准及可信绑定 |

`configured_callable` 表示接入配置齐备，不承诺当前容量一定可用；真实资源仍在调用时原子检查。所选文件下载完成的 `READY` 仅代表所选范围，不意味着已下载完整仓库或已经部署推理后端。

内置 Ollama 权重更新和删除会先核验驻留卸载及未释放预约；有排队、执行或下载任务时返回 409，请在任务结束后重试。自动资源绑定按当前原生模型大小核对；未完成绑定返回 `503 MODEL_BINDING_PENDING`，不会沿用旧权重的预算。旧 Model Hub 或直接操作原生管理端口的写入方，应先停止该模型并确认卸载，再变更共享权重；进程内互斥不覆盖外部写入方。

应用身份以 `userinfo` 核验；正式入口为 `v-scheduler`，旧 host alias 和已保存的兼容地址继续有效；不能用普通用户或其他应用代替执行应用身份。

GPU 槽位是调度并发计数，不是独立显存。统一内存预算只计一份：Thor 的 SenseVoice、Kokoro 和 CAM++ 使用实测的 4 GiB 共享内存预算；较大语音与音乐模型使用各自校准。192 的 CPU 语音记录为 1.75 GiB、GPU 并发计数 0，不因统一内存就自动改为 GPU 执行。

网关的管理员权限通过同一 VOS 的 `user/check` 核验角色、启用及删除状态；仅凭用户名或普通用户令牌不能开启强制尝试。

语音绑定的恢复与安装使用数据库内当前已批准的节点预算，不再用旧启动文件二次否决。已落盘但尚未安装进内存的 revision 会自动恢复；预算缩减仍须重新通过当前节点校验，停止证明与原许可不变。

内置 Ollama 的驻留池以服务及模型分别管理，可同时保留 QA、Embedding、Rerank。空闲许可继续续租并保留原生后端刚确认的实际模型内存；`park-resident` 仅对内置身份开放，同时核验原生计算槽位为零并轮换执行凭据。下一次 `reuse-resident` 在节点锁内恢复完整预算，检查其他预约、实时压力和系统余量后才允许计算。跨模型调用不会无条件卸载其他空闲模型；预算不足时才从最早空闲模型开始确认卸载。第三方应用继续使用标准许可/执行/停止接口，不能借用内置驻留转换权限。


优先级属于每次请求/任务：网关请求使用 `X-VScheduler-Priority: high|interactive|background`，异步任务使用 `scheduling.priority`，同级按先到先服务并支持等待老化。管理员已放行的请求直接进入调用，不被普通等待队列阻塞；`force_admission` 仍只接受已核验管理员并保留硬预算与最小系统余量。高优先级请求可设置 `allow_preemption:true`，被抢占任务必须声明 `preemptible:true` 且具备已批准的停止/恢复能力。模型名称、模型文件或模型卡片不带任务优先级。相同服务实例的权重共享一份驻留，不按请求数重复计费；不同进程/容器实际加载的副本仍分别计入内存。第三方执行应用应上报实际驻留基线与单次执行增量，未提供原生共享/停止证据时不自动推定可共享。

校准的自带 Ollama 请求省略 `options.num_predict` 时，网关从本次 `max_tokens` 生成原生输出限制；省略请求输出限制时才使用校准默认值。上下文长度、批量和模型内存预算仍按当前校准参数检查，不因较小输出请求重复增加模型权重。


### 原生应用统一等待准入

原生执行端通过 POST /scheduler/api/v1/permits/wait 申请准入，JSON 为 {"request":原 permits 请求,"wait_seconds":30}；默认等待 30 秒，X-VScheduler-Queue-Wait-Seconds 可设为 0..300，0 表示立即尝试。等待只保存身份与顺序，不预约模型权重，不启动或重放推理；超时返回 429 QUEUE_TIMEOUT。V-Voice、Desensitize、V-Sub 在本地执行锁之前进入统一队列，同一已批准原生进程只保留一条执行通道；不同进程的实际副本分别预算。授权强制请求先行，其后按本次任务优先级、等待老化和到达顺序执行。其他应用申请资源不会无条件卸载空闲 Ollama，只有内存不足才请求卸载，确认停止后才释放预算。

## Provider 与模型能力声明

使用「模型与上游」页面选择 provider 预设并填入自己的服务凭据，测试后勾选要导入的模型。供应商和模型 ID 分开管理；支持修改中转 Base URL。不会因选择供应商就承诺所有模型都支持工具、图片、Responses 或 Messages。按上游实际协议配置连接。普通客户端可以用同一个聊天模型 ID 调用网关的 `/v1/chat/completions` 和 `/v1/messages`。网关将请求、JSON 响应和 SSE 转换为对应格式。不要把需要独立签名或 OAuth 的供应商当作普通 Bearer API。

模型能力和支持接口均为有限选项复选框，适用于模型元数据、上游逐模型配置和单模型注册。普通聊天协议缺失声明时补全 `capabilities=["chat","completion"]`、`endpoints=["chat_completions"]`；Anthropic 默认 `messages`。旧持久化模型在读入时同样补全，Harness 可从 `GET /api/v1/models` 获取明确接口。显式接口优先；Embedding、Rerank、图像、语音和决策能力按各自接口保留，不默认声明聊天。仅有实际图片输入能力才勾选 `vision`，支持工具调用才勾选 `tools`。已有未知扩展标记保留，界面不提供任意字符串新增入口。

### Jev 原生集成与转发

选择 TypeSafe / Jev，协议 `typesafe`，Base URL `https://api.typesafe.ai/v1`；也可填实现相同协议的自有中转地址。测试调用原生 `GET /models`，按 `models[].name` 展示可用模型和别名；指定模型测试使用 `POST /systemone`，不会向聊天接口发送 ping。

调用方使用统一网关地址，供应商密钥仍只配置在上游中：

```sh
curl http://v-scheduler:8080/v1/systemone \
  -H 'Content-Type: application/json' \
  -d '{"model":"ai.typesafe.api/jev-latest","state":"I was charged twice","questions":{"billing":{"type":"noul","instructions":"Is this about billing?"}}}'
```

`model` 使用网关列表中的真实 `qualified` ID；自定义中转的前缀可能不同。局域网入口为 `http://<vos-host>:22888/v1/systemone`（端口以安装配置为准）；VOS 同域页面为 `/api/com.ictrek.v-scheduler/v1/systemone`。需要鉴权时携带自己的 VOS Bearer 或网关 Key；不向调用方下发供应商 Key。受限应用凭据保持原有端点白名单，不自动扩大权限。

请求的 `state`、`questions`、`assets` 及 TypeSafe 功能头保持原协议，网关只将模型名改为上游原生 ID；返回 `answers`、概率、置信度、usage，不包装成聊天文本。支持 choice、noul、score 等上游当前原语；图像和长上下文等扩展仍受供应商自身能力及功能头要求约束。System One 不支持 SSE。工作台选择 Jev 模型和 System One 后输入包含 `state`、`questions` 的 JSON 即可测试。

Jev 是结构化决策模型，能力 `decision`，接口 `systemone`；Harness 聊天选择器应排除它，而普通聊天模型必须可见。原生协议参考：[System One](https://docs.typesafe.ai/api/system-one)、[模型列表](https://docs.typesafe.ai/api/list-models)。

### Ollama 能力自动识别

内置三个 Ollama，以及上游页使用 `ollama` 协议添加的自建 Ollama，会逐模型读取同源 `POST /api/show` 的 `capabilities`，识别 completion、vision、tools、thinking、embedding / rerank 等真实声明并映射到接口与复选框。旧的手动 OpenAI-compatible Ollama 上游会先通过同源 `GET /api/version` 识别服务器，通常无需重新添加。不会按模型 ID 或参数规模猜能力，也不会因为模型名含 VL、Rerank 就声明视觉或排序。

旧版服务缺失能力列表但暴露非空 `projector_info` 时，可据实际投影器元数据保留视觉能力；仍无信息时按已配置实例角色或普通聊天协议保守回退，不默认开启工具或推理。识别只读取元数据，不预热模型或加载权重。Ollama Cloud 的原生能力接口可用时同样读取，不可用时保留保守声明。

自动发现的能力可在复选框中手动修正；手工修改保存为 `metadata_override=true`，后续刷新保留修正与模型选择范围。选择「重新识别上游能力」清除该标记并重新读取元数据；API 可先 `PATCH /api/v1/models` 传入 `model`、`upstream_id`、`metadata_override=false`，再 `POST /api/v1/upstreams/{id}/refresh`。普通聊天缺失能力的默认补全和其他专用模型接口隔离规则仍适用。

支持 decision 的 Ollama 模型也自动映射到 `/v1/systemone`，使用相同的原生请求与响应；需要上游 Ollama 版本和模型实际支持，不映射为聊天。参考 [Ollama System One](https://docs.ollama.com/api/systemone)。

### 模型注册 API 与自动能力识别

POST /api/v1/registrations 支持 ollama、typesafe 及现有协议。Ollama 可省略 models 自动发现，也可用 model 或 models 指定子集；两种方式均读取 /api/show，自动识别 vision、tools、thinking、embedding、rerank、decision。能力与接口覆盖顺序为自动识别、顶层 capabilities/endpoints、models 内逐模型声明、model_capabilities/model_endpoints 映射；后者优先，声明能力而未声明接口时重新推断接口，避免专用模型误带聊天接口。普通聊天无声明默认 Chat Completions；Jev 为 decision/systemone。心跳只续租；模型或能力变更时使用相同 service_id 重新注册。

```bash
curl http://v-scheduler:8080/api/v1/registrations \
  -H "Authorization: Bearer $VOS_TOKEN" -H 'Content-Type: application/json' \
  -d '{"service_id":"my-ollama","protocol":"ollama","base_url":"http://my-ollama:11434/v1","models":[{"id":"qwen3.5:2b"},{"id":"bge-m3:latest"}],"ttl_seconds":90}'
```

不传 `models` 即发现上游模型列表；仅传 `model` 可注册单模型。需要修正时可添加 `model_capabilities: {"模型原生ID":["vision","completion"]}` 与 `model_endpoints: {"模型原生ID":["chat_completions"]}`；`rerank` 对应 `/v1/rerank`，`embedding` 对应 `/v1/embeddings`，不能因是多模态模型就虚报其他能力。调用 `POST /api/v1/registrations/{upstream_id}/heartbeat` 按返回的 heartbeat_after_seconds 续租；重注册沿用同一 service_id、身份和可见范围，过期后重新注册。注册和推理沿用统一鉴权；注册模型不等于自动获得本地预算、执行器审批或强制放行权限，资源调度仍按前文统一流程执行。

能力数组省略或为空表示保留自动识别/默认值。核心能力值为 `chat`、`completion`、`vision`、`tools`、`thinking`、`embedding`、`image_embedding`、`rerank`、`image_generation`、`image_edit`、`image_variation`、`video_generation`、`asr`、`tts`、`translation`、`moderation`、`face_recognition`、`person_reid`、`ocr`、`video_structure`、`decision`；已有上游扩展标记仍保留。声明能力不增加上游实际功能。

## OpenAI 与 Anthropic 聊天客户端

模型 ID 从 `GET /v1/models` 读取。同一个 ID 可用于两个接口，`auto` 也可以替换下例中的 ID。下面的密钥是 V-Scheduler 网关密钥。

```bash
GATEWAY=http://v-scheduler:8080
MODEL=api.deepseek.com/deepseek-flash
curl -fsSN "$GATEWAY/v1/messages" \
  -H "x-api-key: $GATEWAY_KEY" -H 'anthropic-version: 2023-06-01' \
  -H 'Content-Type: application/json' \
  -d "{\"model\":\"$MODEL\",\"max_tokens\":64,\"stream\":true,\"messages\":[{\"role\":\"user\",\"content\":\"Say hello.\"}]}"
curl -fsS "$GATEWAY/v1/chat/completions" \
  -H "Authorization: Bearer $GATEWAY_KEY" -H 'Content-Type: application/json' \
  -d "{\"model\":\"$MODEL\",\"max_tokens\":64,\"messages\":[{\"role\":\"user\",\"content\":\"Say hello.\"}]}"
```

Messages 示例去掉 `"stream":true` 即返回 JSON。工具和图像输入取决于模型能力。跨协议请求请使用网关可转换的字段。

## Auto 自动选模型

`auto` 是始终在 `/v1/models` 返回的虚拟聊天模型，无需管理员开启开关。默认使用 balanced 策略和本地 rules；候选留空时自动从调用者可见的聊天模型中选型。手工勾选后只使用指定候选并执行其档位约束。旧 `enabled=false` 不再阻止发现或调用；无可用候选返回 503，不隐藏 Auto。云端许可和资源准入继续生效。

管理员在「Auto 自动选型」勾选候选，也可通过网关 `GET /api/v1/auto-routing/candidates` 获取模型实例，`GET /api/v1/auto-routing` 获取配置和 revision，然后 `PUT /api/v1/auto-routing` 完整替换候选与策略。两种方式保存同一份持久配置。客户端通过 `POST /v1/chat/completions` 或 `POST /v1/messages` 传入 `model=auto`；`POST /api/v1/auto-routing/test` 仅测试选型。默认本地规则可离线运行，Jev 为需单独同意发送分类内容的可选分类器。模型调用继续遵守权限、能力、上下文与调度准入。

完整字段、复制即用的 cURL、Jev 配置、候选档位、流式、会话及错误处理见 [Auto 接入指南](auto-routing.md)。

## 可选的应用计算启动与停止接口

应用登记已批准执行器时可附带 `controls`，填写 `executor_id`、可选 `start_url` 及 `stop_url`；控制地址限定在该执行器已批准的服务 origin 内。`POST /scheduler/api/v1/integrations/executions` 先申请预算，再由 Scheduler 调用应用启动 API；`POST /scheduler/api/v1/permits/{id}/stop` 会主动调用停止/卸载 API，并在匹配的原生停止回执后释放预算。省略控制字段的应用保持原协议。节点管理的「应用统一接入」也支持启动已注册计算与停止。

注册 JSON、请求幂等、许可认领、正常完成、重启恢复与完整停止回执示例见 [应用计算启动与停止指南](application-compute-controls.md)。


<a id="native-provider-runtime"></a>
## 一处配置与原生 Provider 运行时

从首页「去配置上游模型」进入统一工作区，添加上游、测试并选择模型；单个模型同样保存到一个有明确服务网址的上游，不要求手工维护租约。由应用主动维护的服务仍通过注册与心跳接口接入，界面的「更多接入 → 注册模型服务」保留此流程。按上游或应用来源分组、搜索网址或能力即可查找设置。模型权重下载、选中文件、更新及推理服务管理位于「权重管理」。现有共享目录、路由、身份、host alias 和内外端口均不改变。

配置后 VOS 内应用仍调用 `http://v-scheduler:8080/v1`；私有上游仅所有者与管理员可见可用，共享上游对允许的调用者开放，修改与路由设置由所有者或管理员管理。本机/自建与云服务描述服务位置、模型前缀和资源责任，不等同于放行开关；实际内网计算来源仍按原策略准入。路由权重与并发在上游设置中调整，单模型放行和预算在模型设置中调整，任务优先级随请求提交。

### Models.dev 目录与现有运行时

供应商预设统一读取 `GET /api/v1/provider-catalog`，单个供应商的模型元数据由 `GET /api/v1/provider-catalog/{provider}` 提供。目录随包提供离线快照，优先恢复上次有效缓存，每 6 小时更新 Models.dev；网络不可达、超限或数据无效时保留旧目录，仅记录日志。`V_SCHEDULER_MODELS_DEV_URL` 可指定元数据源。SDK/npm 名称是数据，不会从目录动态安装或执行代码。

Models.dev 提供目录与能力元数据。网关根据供应商和模型选择原生协议，并为兼容协议提供透明代理。具有不同地区、产品和鉴权方式的连接可分别配置。同一模型 ID 在不同上游的连接可以独立管理。

OpenRouter 的 `pi` 连接沿用 `openrouter` 供应商 ID 和原有 API Key 或已授权访问令牌。网关根据模型目录自动选择 Chat Completions 或 Anthropic Messages。客户端继续使用网关的 `POST /v1/chat/completions`，流式和非流式请求字段保持一致。

### API 配置

上游添加、探测、编辑与应用注册沿用现有契约：

| 字段 | 说明 |
| --- | --- |
| `protocol` | 原生供应商连接用 `pi`；普通兼容连接继续使用 `openai`、`chat_completions` 或 `anthropic`；Ollama、Jev 及业务协议保持原义 |
| `provider` | `pi` 模式使用现有 pi-ai Provider ID；兼容模式可选填 Models.dev ID，作为模型能力的元数据来源 |
| `api_key` | 原有服务密钥；编辑留空保留，不回显 |
| `provider_credentials` | 仅供原生供应商模式的私有 JSON：`api_key` 或已授权的 `oauth`；省略/null 保留原凭据，切换目标须显式重填 |
| `base_url` | 界面原生供应商预设保留原有默认地址，兼容模式使用供应商兼容 API URL；显式自定义地址不迁移 |
| 模型及能力字段 | 沿用 `models`、`model_capabilities`、`model_endpoints`；手工设置和上游明确声明优先 |

普通兼容供应商例子：

```json
{
  "name": "DeepInfra",
  "kind": "cloud",
  "base_url": "https://api.deepinfra.com/v1/openai",
  "protocol": "chat_completions",
  "provider": "deepinfra",
  "api_key": "<provider-key>",
  "visibility": "private"
}
```

原生供应商例子：`{"name":"DeepSeek Native","kind":"cloud","protocol":"pi","provider":"deepseek","base_url":"https://api.deepseek.com","api_key":"<provider-key>"}`。OAuth 继续使用已授权的 `{"type":"oauth","access":"...","refresh":"...","expires":<Unix毫秒>,...}`；Scheduler 的 Rust 运行时执行供应商刷新，原来的私有缓存、凭据作用域和 0600 权限保留。初次授权仍由供应商支持的客户端完成，应用不新增登录向导。Bedrock/Vertex/Azure/Cloudflare 的区域、项目和账号配置沿用原 `provider_credentials.env`，不继承其他连接的凭据。

添加 OpenCode 时，在「模型与上游」选择 OpenCode Zen（`provider: "opencode"`）或 OpenCode Go（`provider: "opencode-go"`）。两者均使用连接自己的 `api_key`，也可在高级配置中填写 `provider_credentials.env.OPENCODE_API_KEY`。探测会返回所选产品的聊天目录，实际可调用范围由 OpenCode 账号决定。通过 Scheduler 的 `POST /v1/chat/completions` 使用模型时，Scheduler 按模型选用上游协议，原有管理和调用字段保持兼容。

To add OpenCode under **Models and upstreams**, select OpenCode Zen (`provider: "opencode"`) or OpenCode Go (`provider: "opencode-go"`). Set the connection's `api_key` or set `provider_credentials.env.OPENCODE_API_KEY` in its advanced settings. Discovery lists chat models for the selected product. The OpenCode account controls access to individual models. Calls through the Scheduler's `POST /v1/chat/completions` use the upstream protocol appropriate to the selected model and retain the existing request and response fields.

在「模型与上游」选择 Vercel AI Gateway（`provider: "vercel-ai-gateway"`）。使用该连接的 `api_key`，或在高级配置中填写 `provider_credentials.env.AI_GATEWAY_API_KEY`。聊天目录按模型标记图片与推理能力。调用使用 Scheduler 的 `POST /v1/chat/completions`，网关将请求转换为 Vercel 的 Messages 协议。

Under **Models and upstreams**, select Vercel AI Gateway (`provider: "vercel-ai-gateway"`). Enter the connection's `api_key` or set `provider_credentials.env.AI_GATEWAY_API_KEY` in advanced settings. The chat catalog identifies which models support images and reasoning. Send requests to the Scheduler's `POST /v1/chat/completions`. The gateway uses the Vercel Messages protocol upstream.

Google Vertex AI（`provider: "google-vertex"`）的 Express 连接可使用 `api_key` 或 `provider_credentials.env.GOOGLE_CLOUD_API_KEY`。通过 Scheduler 的 `POST /v1/chat/completions` 调用目录中的模型时，网关使用 Vertex publisher 模型路径，并在请求头中发送该连接的 Key。[Google Cloud Express Mode](https://docs.cloud.google.com/gemini/platform/models/start/express-mode/overview?hl=en)

For Google Vertex AI Express (`provider: "google-vertex"`), set `api_key` or `provider_credentials.env.GOOGLE_CLOUD_API_KEY`. Calls to catalog models through Scheduler's `POST /v1/chat/completions` use the Vertex publisher model path and send the connection's key in the upstream request header. [Google Cloud Express Mode](https://docs.cloud.google.com/gemini/platform/models/start/express-mode/overview?hl=en)

OpenAI Codex（`provider: "openai-codex"`）使用已授权的订阅凭据。`provider_credentials` 包含 `type: "oauth"`、`access`、`refresh` 和 Unix 毫秒单位的 `expires`。Scheduler 在过期后更新该连接的凭据，并通过 Codex Responses 上游处理 `POST /v1/chat/completions` 的流式和非流式请求。

OpenAI Codex (`provider: "openai-codex"`) uses previously authorized subscription credentials. Set `provider_credentials` to `type: "oauth"`, `access`, `refresh`, and `expires` in Unix milliseconds. Scheduler renews the connection's expired credentials and routes streaming and nonstreaming `POST /v1/chat/completions` calls through Codex Responses.

GitHub Copilot（`provider: "github-copilot"`）可用连接的 `api_key`、`provider_credentials.env.COPILOT_GITHUB_TOKEN` 或已授权的 OAuth 凭据。OAuth 连接的模型列表按该账号可用模型过滤，企业账号沿用凭据中的 `enterpriseUrl`。通过 Scheduler 的 `POST /v1/chat/completions` 调用时，网关按模型选择对应的 Copilot 协议。

GitHub Copilot (`provider: "github-copilot"`) accepts the connection's `api_key`, `provider_credentials.env.COPILOT_GITHUB_TOKEN`, or previously authorized OAuth credentials. OAuth discovery filters the catalog to models available to that account. Enterprise connections use the credential's `enterpriseUrl`. Requests to Scheduler's `POST /v1/chat/completions` use the Copilot protocol selected for the model.

Amazon Bedrock（`provider: "amazon-bedrock"`）可用连接的 `api_key` 或 `provider_credentials.env.AWS_BEARER_TOKEN_BEDROCK`，也可填写该连接专用的 AWS 区域与凭据配置。通过 Scheduler 的 `POST /v1/chat/completions` 调用时，网关使用 Bedrock ConverseStream 并提供流式或汇总响应。可用模型取决于连接所在区域和账号权限。[AWS Bedrock Runtime Rust SDK](https://docs.rs/crate/aws-sdk-bedrockruntime/1.151.0)

Amazon Bedrock (`provider: "amazon-bedrock"`) accepts the connection's `api_key` or `provider_credentials.env.AWS_BEARER_TOKEN_BEDROCK`. You can also configure the AWS Region and credentials for that connection. Scheduler's `POST /v1/chat/completions` uses Bedrock ConverseStream and can return streaming or aggregated responses. Model availability depends on the connection's Region and account permissions. [AWS Bedrock Runtime Rust SDK](https://docs.rs/crate/aws-sdk-bedrockruntime/1.151.0)

Bedrock 的 HTTP(S) 代理沿用该连接的 `provider_credentials.env`。按上游协议填写 `HTTP_PROXY` 或 `HTTPS_PROXY`，或用 `ALL_PROXY` 设置默认代理。`NO_PROXY` 可用逗号或空白分隔直连主机和可选端口。也接受各字段的小写形式，小写值优先。自定义上游需要 HTTP/1.1 时设置 `AWS_BEDROCK_FORCE_HTTP1` 为字符串 `"1"`。调用仍使用 `POST /v1/chat/completions`。

Set the Bedrock connection's HTTP(S) proxy under `provider_credentials.env`. Set `HTTP_PROXY` or `HTTPS_PROXY` for the corresponding upstream scheme, or use `ALL_PROXY` as a default. List hosts and optional ports to bypass in `NO_PROXY`, separated by commas or whitespace. Lowercase names are also accepted and take precedence. Set `AWS_BEDROCK_FORCE_HTTP1` to the string `"1"` when a custom upstream requires HTTP/1.1. The inference endpoint is `POST /v1/chat/completions`.

Kimi Code（`provider: "kimi-coding"`）继续支持 API Key 和已授权的 OAuth 凭据。OAuth 连接使用 `provider_credentials` 的 `type`、`access`、`refresh` 和 `expires` 字段。过期后先更新该连接的凭据，再使用与现有聊天 API 相同的模型 ID 调用。

Kimi Code (`provider: "kimi-coding"`) accepts an API key or previously authorized OAuth credentials. Enter the OAuth `type`, `access`, `refresh`, and `expires` fields under `provider_credentials`. Scheduler renews expired credentials for the connection and retains the same model ID when calling the chat API.

OpenAI、xAI 和 Meta 订阅连接继续使用已有 `provider_credentials`。OpenAI 的 `clientId` 是原授权签发的动态客户端 ID，授权范围需包含 `chatgpt.tokens.use.direct`。xAI 刷新响应省略 `refresh_token` 时保留原令牌。Meta 使用已授权的身份令牌重新签发推理 Key。凭据失效时，在供应商支持的客户端重新授权并更新连接，调用仍用 `POST /v1/chat/completions`。

OpenAI, xAI, and Meta subscription connections keep their existing `provider_credentials`. OpenAI uses the issued `clientId` and requires the `chatgpt.tokens.use.direct` scope. xAI retains the stored refresh token if a refresh response omits its replacement. Meta uses the previously authorized identity token to mint a new inference key. If authorization expires, reconnect with the provider's supported client and update the connection. Inference continues through `POST /v1/chat/completions`.

Rust 网关统一处理原生模式的身份、路由、资源许可、队列与停止确认。DeepSeek、Gemini 和 Claude 的 API Key 请求由 Rust 直接发送。可从连接配置的 `provider_credentials.env` 读取 `DEEPSEEK_API_KEY`、`GEMINI_API_KEY` 或 `ANTHROPIC_API_KEY`，以及 Anthropic 的 Bearer 配置 `ANTHROPIC_AUTH_TOKEN`。Gemini 和 Claude 的文本、内嵌图片、函数工具调用和受支持的 `reasoning_effort` 继续使用相同的 Chat Completions 请求格式。原生模式无需额外的容器或公开端口，取消请求会关闭对应上游连接。

Claude 工作负载身份沿用 `protocol: "pi"`、`provider: "anthropic"`。在「模型与上游」的高级配置中，通过 `provider_credentials.env` 填写 `ANTHROPIC_FEDERATION_RULE_ID`、`ANTHROPIC_ORGANIZATION_ID` 和运行环境内的 `ANTHROPIC_IDENTITY_TOKEN_FILE` 路径。按规则要求提供 `ANTHROPIC_WORKSPACE_ID`，也可提供 `ANTHROPIC_SERVICE_ACCOUNT_ID`。该路径需指向身份提供商投递到运行环境的 JWT 文件。已有 API Key 或 Bearer 连接优先使用显式凭据。网关使用 HTTPS 交换短期令牌，并在令牌将过期时重新读取文件。调用仍走 `POST /v1/chat/completions`。收到 401 时，检查文件是否已轮换、规则与工作区是否匹配，以及 Claude Console 的认证记录。 [Claude 工作负载身份字段和错误参考](https://platform.claude.com/docs/en/manage-claude/wif-reference)

Claude Workload Identity Federation uses `protocol: "pi"` and `provider: "anthropic"`. In the advanced **Models and upstreams** settings, set `ANTHROPIC_FEDERATION_RULE_ID`, `ANTHROPIC_ORGANIZATION_ID`, and the mounted `ANTHROPIC_IDENTITY_TOKEN_FILE` path under `provider_credentials.env`. Set `ANTHROPIC_WORKSPACE_ID` when required by the rule and optionally set `ANTHROPIC_SERVICE_ACCOUNT_ID`. Mount the identity provider's projected JWT where Scheduler can read it. An explicit API key or Bearer token takes precedence. Scheduler exchanges short-lived tokens over HTTPS and rereads the file before expiry. Inference still uses `POST /v1/chat/completions`. On a 401, check token rotation, the federation rule and workspace, and the authentication events in the Claude Console. [Claude WIF reference](https://platform.claude.com/docs/en/manage-claude/wif-reference)

已有 Claude OAuth 连接继续沿用 `provider_credentials` 的 `type: "oauth"`、`access`、`refresh` 和 Unix 毫秒单位的 `expires`。Scheduler 更新即将过期的凭据，并按连接保存轮换后的令牌。供应商返回授权失效时，应使用已有授权流程更新该连接的凭据。支持在对话中途更新系统指令的 Claude 和 OpenAI 模型会按模型的原生协议保留指令位置。

Existing Claude OAuth connections retain `type: "oauth"`, `access`, `refresh`, and the Unix-millisecond `expires` field under `provider_credentials`. Scheduler renews expiring credentials and stores the rotated token for that connection. If the provider rejects authorization, renew it through the existing authorization flow and update the connection. For Claude and OpenAI models that support mid-conversation system instructions, Scheduler preserves instruction placement in the native protocol.

Groq、Cerebras、NVIDIA 和 Together 原生模式接受现有 API Key，也支持从连接配置的 `provider_credentials.env` 读取对应的 `GROQ_API_KEY`、`CEREBRAS_API_KEY`、`NVIDIA_API_KEY` 或 `TOGETHER_API_KEY`。Rust 传输沿用模型目录和 Chat Completions 请求格式，包括 SSE、函数工具和模型支持的推理档位。

Ant Ling、Moonshot AI、Moonshot AI CN、Xiaomi、Z.AI 和 Z.AI Coding CN 的原生 API Key 请求采用同一接入格式。各自支持的环境变量名为 `ANT_LING_API_KEY`、`MOONSHOT_API_KEY`、`XIAOMI_API_KEY`、`ZAI_API_KEY` 和 `ZAI_CODING_CN_API_KEY`。Moonshot AI 两个区域使用相同的字段名，各连接按各自保存的凭据调用。

OpenAI 原生模式使用商用 API Key 或 `provider_credentials.env.OPENAI_API_KEY` 时，Rust 会把支持的对话请求转换为 OpenAI Responses，返回原有的对话响应。支持文本、内嵌图片、函数工具及模型支持的推理档位。使用 ChatGPT 订阅 OAuth 的连接保留原有鉴权流程。

### 能力与验证边界

上游明确返回的元数据及 `metadata_override=true` 优先。没有声明时，所选 Models.dev 供应商可补充已知聊天模型的有限能力；Rust 原生调用可从目录补充模型能力。兼容服务仅在 `/models` 明确不支持（404/405/501）时使用目录回退，401/403 和网络失败不会被目录隐藏。目录就绪不等于账号已授权；可选的 `test_model` 才发送轻量实际请求。

新增供应商优先复用已有兼容协议；目前没有现成运行时的专用协议不会伪装成已支持，界面要求显式提供兼容网关。目录包含的图像/决策类型也不自动变成聊天模型。Ollama 的 embedding/rerank、Jev、图像/语音与异步业务适配继续使用既有入口。

开发验证以原生 Rust 协议的模拟 HTTP 测试覆盖工具、图片、流式/非流式、取消、OAuth 旋转和错误脱敏，另对有授权凭据的代表性服务做真实调用；无需逐家收集 API Key，也不会把整个目录称为已逐家实测。参见 [Models.dev](https://github.com/anomalyco/models.dev) 与 [pi-ai](https://github.com/earendil-works/pi/tree/main/packages/ai)。

### 服务心跳、下线与恢复

手动保存的上游和单模型是持久配置，不因时间到期而失效。主动发现的 Ollama、应用服务由 Scheduler 持续探测；检测不可用后从上游和模型目录移除，恢复后自动发现。内置后端下线仍可在权重管理修复，已知不可用的内置模型请求返回可重试的 `UPSTREAM_UNAVAILABLE`，不会用“租约到期”阻止用户修复。

程序注册服务按以下流程维护存在状态，无需用户部署 Agent：

1. `POST /api/v1/registrations` 提交稳定且独立的 `service_id`、地址、模型声明及 `heartbeat_timeout_seconds`（默认 90，范围 30..3600）。旧字段 `ttl_seconds` 继续兼容，两字段同时提供时须相同。
2. 保存响应的 `upstream_id` 和 `heartbeat_after_seconds`，按返回间隔（默认 30 秒）调用 `POST /api/v1/registrations/{id}/heartbeat`。推荐每次携带完整注册快照；服务首次启动先注册，以后心跳可在记录丢失或 Scheduler 重启后自动重建同一 ID。
3. 已登记服务的普通心跳只更新健康与截止时间，不修改模型、鉴权或预算；模型/地址等变更仍重新注册。`healthy:false` 立即移除目录项，恢复后发送完整快照或重新注册。对于只发送 `{heartbeat_timeout_seconds:90}` 的旧客户端，404 / `REGISTRATION_REQUIRED` 表示需要重新注册，客户端应自动处理。
4. 心跳中断后自动移除动态上游和模型，不保留“租约过期”卡片。清理周期为 1 秒，实际心跳超时按注册配置计算；主动探测按 `V_ROUTER_DISCOVERY_INTERVAL`（默认 30 秒）运行，不通过有费用的模型生成请求探活。
5. 目录移除不等于任务停止或权重卸载，不会释放正在运行的 permit、资源预约或改变既有模型预算；资源仍需原生停止证明才释放。后续同一服务恢复后保留原路由配置。

可自恢复的完整心跳示例：

```json
{
  "service_id": "my-app-worker-1",
  "base_url": "http://my-app-backend:8000/v1",
  "protocol": "chat_completions",
  "models": [{"id":"my-model","capabilities":["chat","completion"],"endpoints":["chat_completions"]}],
  "heartbeat_timeout_seconds": 90,
  "healthy": true
}
```

将此快照发送至 `/api/v1/registrations/registered-my-app-worker-1/heartbeat`，并使用原有管理身份。若初次注册使用私有可见范围、服务密钥或已批准的 scheduler 配置，心跳快照也应保留这些字段；凭据由应用后端私有保存，不放入浏览器或日志。现存记录只续心跳，缺失记录按原注册权限重新建立，不会借心跳绕过所有者权限或预算审批。

模型目录心跳与 `/scheduler/api/v1/integrations/heartbeat` 各自保留职责：前者维护可调用模型存在性，后者维护执行器、运行任务与停止证明；不能用目录下线代替调度停止。


### 界面认证恢复与诊断

应用内已使用 VOS 桥接的 `oauth2.token({grant_type:"refresh_token",refresh_token,client_id})` 维护应用会话，平台登录有效时先后台准备应用凭据；空闲后优先续期，不反复调用依赖平台 JWT 的 `authorize/confirm`。刷新并发合并、授权限频、平台 token 就地轮换、用户切换与退出隔离均保留。所有凭据仅在内存中使用，不能把应用 refresh_token 当作模型服务 key。

偶发认证过期不会把原始 `ExpiredSignature` 或业务校验堆栈显示在主界面。请在「高级管理 → 诊断日志」查看本浏览器会话的安全事件码与阶段；短暂失败保留已加载的模型、预算和页面内容并后台恢复。日志不保存 token、密钥、完整请求/响应或个人身份字段，也不自动上传。上游 provider 凭据错误与 VOS 浏览器身份错误分开处理，避免错误刷新或重复执行推理/修改请求。


### 应用升级后的业务验收

绑定成功只是前置条件。应用升级后应使用原 profile、共享目录和用户配置，先完成当前 worker generation 的完整绑定，再实际调用对应功能；不要只检查发现列表或 `configured: true`。

- 对 Whisper 等托管原生执行，客户端在加载 addon 前读取当前私有绑定的校准执行配置；桌面加速偏好不能绕过该配置选择未经批准的运行库。任务应展示实际后端，用户原偏好保持。V-Sub 当前已批准的 tiny-q5_1 使用 CPU，输入上限、VAD 等参数校验及预算照常执行。
- 普通 HTTP、流式调用和异步任务分别验证实际非空输出、SSE 内容、最终文件/业务结果，同时核对 permit 或任务/资源预约。测试必须关闭目标模型直通，避免误把绕过调度的成功算作通过。
- 验证取消和统一停止时，原生进程退出、权重卸载的确认必须先于资源释放。替换 worker 后重新发现、绑定并再次执行，不能沿用旧 generation 的许可。
- 测试只创建自有合成数据；结束后删除测试知识库、会话、任务和输出，恢复原配置与放行设置。硬件没有已批准模型时应明确列为未覆盖，不借测试擅自批准预算。

已执行的跨应用业务矩阵与发布证据见 [验证记录](validation.md)。

自动候选池的排序指标相同时，使用已核验绑定中的原生权重大小优先选择占用较小的模型，未知大小后置；不根据模型名称猜测规模，不改变手工候选的排序或能力档位，也不绕过实际资源准入。

Auto 候选和策略可通过管理员 `GET/PUT /api/v1/auto-routing` 配置；模型条目的 `configuration_url`、`candidates_url` 指向配置与候选目录。空候选表示自动候选池，PUT 必须带最新 revision。OpenAI Decisions 与 Jev 的结构化分类统一用 `classifier=systemone`，分类模型使用 jev_model/jev_upstream_id，云端分类单独许可。详见 [Auto 配置 API](auto-routing.md#从模型卡片或-api-配置-auto)。

## 设置与返回值的一致性

注册时的 scheduler.mode=direct 与上游界面的直接放行是同一设置：服务器统一保存为 routing.direct。两者都跳过资源许可、模型预算、路由并发与熔断检查；暂停、模型权限和协议能力检查仍生效。API 设置后界面显示相同状态，界面关闭后 API 也读取到 false，正常心跳不会重新开启。模型级修改使用内部 upstream_id/native_model_id；公开调用仍使用模型目录返回的完整 id。

### 模型访问 Key 的完整响应

access_key=true 自动生成时，仅本次响应的 model_access_keys[].api_key 返回完整 Key；请立即保存。字符串表示设置调用方已有的自定义 Key，成功响应只返回模型与 Key 元数据，不回显 api_key。null 表示撤销，返回 key:null。省略 access_key 的注册请求保留已有 Key，不返回原 Key。

GET /api/v1/api-keys 只能查看本人 Key 的 id、name、prefix、models、active 和时间等元数据，不返回明文或 hash。遗失自动生成的 Key 后无法找回，请重新生成或设置替换；该模型旧 Key 随即失效，不影响其他模型及个人 Key。操作需要所有者或管理员的 VOS token，不能使用推理 Key。响应 model 使用内部 upstream_id/native_model_id，与请求可使用的公开完整模型 id 含义不同。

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

### 查看完整请求与响应契约

应用内「API 文档 → 模型与网关 API」展开每个接口后，可查看路径/查询参数、嵌套请求字段、数组和可空分支，以及各 HTTP 状态的响应字段；「调度管理 API」也显示对应操作的契约。网关原始契约可通过 `GET /api/v1/openapi.json?lang=zh-CN` 或 `?lang=en` 获取；控制器与权重管理分别使用各自 OpenAPI。入口/前缀见本文地址表，不要将三份契约的相对路径混用。

成功 JSON 不使用一个统一形状：模型列表是 `{models:[...]}`，上游列表是 `{upstreams:[...]}`，修改模型返回 `{model:{...}}`；创建上游返回 201 与上游对象，删除上游/注册返回 204 无正文。读取 204 时不要执行 JSON 解析。注册恢复心跳可能返回完整注册结果，正常心跳返回 online 元数据，主动下线返回 removed/registration_required。Key 明文返回规则见「模型 Key 的请求与响应」；查询接口不会读取已存 Key 明文。完整操作索引与响应说明见 [API reference](api-reference.md#response-contracts--响应字段与状态)。


<a id="model-domains"></a>

## 模型适用领域

模型适用领域是独立于模型能力、协议和调度策略的多选分类。现有模型默认 `general`（通用）；内置分类包括法律、数学、物理、医药、化学、生物、工程、计算机、金融、教育和人文。可保留通用并同时选择专业领域。

在“模型与上游”添加单个模型、添加上游所选模型或注册模型时，展开“适用领域（可多选）”。已添加的手动模型在“编辑元数据”中修改；托管/发现模型在“模型设置 → 适用领域”中修改。填写“新增共享分类名称”并点“新增分类”，创建后自动勾选，其他模型可立即复用。自定义分类在该 V-Scheduler 实例内共享，名称不要包含私密信息。领域不是对模型真实专业水平的认证，Auto 会使用这些标注匹配当前步骤；领域不改变模型能力或访问权限。

API 地址仍使用 `http://v-scheduler:8080`，VOS 前端同域为 `/api/com.ictrek.v-scheduler`，外部访问使用实际宿主机映射端口（默认 22888）。管理操作使用 VOS 用户 token，个人/模型推理 Key 不授予修改权限。只能修改自己可管理的模型，管理员可管理其他模型。

先通过 `GET /api/v1/model-domains` 获取 `{domains:[{id,name,builtin}]}`。新增分类用 `POST /api/v1/model-domains` 和 `{name:"专利"}`，新增返回 201 `{domain:{id,name,builtin:false},created:true}`，同名分类去空白并忽略大小写去重，返回 200 和已有 ID。自定义 ID 为稳定的 `custom-...`，后续使用 ID 而不是名称；名称长度 1–80 字符，无控制字符，最多 1000 个自定义分类。当前不提供重命名或删除分类接口。

```sh
curl --fail-with-body http://v-scheduler:8080/api/v1/model-domains \
  -H "Authorization: Bearer $VOS_TOKEN"
curl --fail-with-body -X POST http://v-scheduler:8080/api/v1/model-domains \
  -H "Authorization: Bearer $VOS_TOKEN" -H 'Content-Type: application/json' \
  -d '{"name":"专利"}'
curl --fail-with-body -X PATCH http://v-scheduler:8080/api/v1/models \
  -H "Authorization: Bearer $VOS_TOKEN" -H 'Content-Type: application/json' \
  -d '{"upstream_id":"my-provider","model":"my-model","domains":["law","mathematics"]}'
```

模型编辑 `PATCH /api/v1/models` 支持 `domains`，可与手动模型的其他元数据一起提交；只提交 model、upstream_id、domains 时也适用于已发现或应用托管模型，不改变其能力。注册 `POST /api/v1/registrations` 以及手动上游创建/编辑均支持顶层 domains 作为本次所选模型默认值；`models[].domains` 可逐模型覆盖。字段省略时保留已有设置，即使刷新上游、心跳恢复或重新注册也不丢失；`[]` 明确重置为通用，null、未知 ID 或非字符串元素返回 400。每个模型最多 32 个领域，重复 ID 去重。恢复心跳不会用旧注册快照覆盖已持久化的用户编辑。

```json
{
  "service_id": "my-vllm",
  "protocol": "chat_completions",
  "base_url": "http://my-vllm:8000/v1",
  "domains": ["general"],
  "models": [{"id":"my-model","endpoints":["chat_completions"],"domains":["law","medicine"]}]
}
```

批量操作使用 `PATCH /api/v1/models/domains`，完整替换全部目标的领域。每批 1–200 项，逐项提供 upstream_id 和 model（目录 ID 或原生 ID）。即使两个上游具有同名模型，也按上游分别设置。服务先校验全部目标及管理权限，再一次提交；任一目标无权限、不存在、分类非法或持久化失败时全部不修改。成功返回 `{updated:2,domains:["law"]}`，updated 是去重后的目标数量。

```json
{
  "models": [
    {"upstream_id":"provider-a","model":"same-model"},
    {"upstream_id":"provider-b","model":"same-model"}
  ],
  "domains": ["law"]
}
```

`GET /api/v1/models` 在每个模型上返回 domains，并在顶层返回 domain_catalog；`GET /v1/models` 的真实模型条目也包含 domains。领域及共享分类持久保存在原注册表内，不需要迁移现有模型文件或更改调用 model ID。401/403 分别处理登录/管理权限，400 修正输入，404 核对模型及上游；存储失败返回 500，不应当作成功。

### 请求与返回速查

| 方法及路径 | 必填字段 | 成功返回 |
| --- | --- | --- |
| GET `/api/v1/model-domains` | 无请求体 | 200：domains 数组，每项 id/name/builtin |
| POST `/api/v1/model-domains` | name：字符串 | 201 新增或 200 已存在：domain 对象、created 布尔值 |
| PATCH `/api/v1/models` | model、upstream_id、domains | 200：`{model:{...原有模型字段,domains:[...]}}` |
| PATCH `/api/v1/models/domains` | models 数组、domains 数组 | 200：`{updated:去重目标数,domains:[...]}` |

```sh
curl --fail-with-body -X PATCH http://v-scheduler:8080/api/v1/models/domains \
  -H "Authorization: Bearer $VOS_TOKEN" -H 'Content-Type: application/json' \
  -d '{"models":[{"upstream_id":"provider-a","model":"same-model"},{"upstream_id":"provider-b","model":"same-model"}],"domains":["law"]}'
```

未知分类示例：HTTP 400，响应的 `error.code` 为 `INVALID_REQUEST`，`error.message` 为 `unknown domain ID; create the category first`；先创建分类并使用返回的 ID，再重试。缺少管理权限为 HTTP 403 / FORBIDDEN；完整错误信封沿用现有网关契约，保留 request_id 用于排查，不记录 token。对模型领域的写操作要求 upstream_id；其他旧版元数据修改请求不因此改变必填规则。共享分类读取沿用网关发现鉴权（包括允许的推理 Key），写操作仍要求 VOS 用户/管理员身份。

自动发现和注册模型也可编辑领域，但该操作不授予修改托管服务能力或配置的权限。统一 `/v1/models` 目录的 domains 扩展针对没有 X-VRouter-Upstream 的目录请求；显式透传某个上游的原生 `/models` 响应不保证带此扩展。Auto 虚拟入口可由管理员设置领域；业务操作条目不是领域设置目标。

### 内置分类 ID

| ID | 名称 |
| --- | --- |
| `general` | 通用 |
| `law` | 法律 |
| `mathematics` | 数学 |
| `physics` | 物理 |
| `medicine` | 医药 |
| `chemistry` | 化学 |
| `biology` | 生物 |
| `engineering` | 工程 |
| `computing` | 计算机 |
| `finance` | 金融 |
| `education` | 教育 |
| `humanities` | 人文 |

心跳的领域字段只是完整恢复快照中的元数据：普通心跳及已知服务恢复均保留持久设置，不用于修改领域；首次创建未知服务的完整心跳才采用快照领域。修改现有模型请使用 PATCH /api/v1/models、批量接口或重新 POST /api/v1/registrations。内置分类的 API name 为规范名称，界面会本地化显示；自定义名称保留创建者填写的文字。

### Auto 按步骤选择领域与复杂度

在 Auto 配置页的“适用领域（可多选）”选择允许使用的领域，也可直接新增共享分类。只选 `general` 时不限制候选模型领域，兼容原默认候选池；选择专业后，候选至少有一个所选领域才合格，同时保留 `general` 可使用标注通用的回退模型。所有候选仍需通过身份可见性、协议/工具/视觉能力、上下文上限、复杂度档位和资源准入检查，领域匹配不会绕过这些条件。

每次请求都会对当前步骤重新分类：规则读取最新用户消息，工具续轮参考最近消息及工具名/参数；不确定则为通用。规则按内置关键词及自定义分类名称匹配，是启发式判断。启用聊天模型或 Jev/OpenAI Decisions/System One 分类器时，会向分类器提供当前可见候选使用的领域词表（最多 64 类）；有效且置信度至少 0.7 的领域结果优先使用，缺失/非法/低置信度的领域结果回退规则。旧分类器只返回任务/复杂度也能继续使用。整体分类失败/超时仍使用既有规则回退，分类费用/云端许可保持原配置。

先匹配当前专业，再按均衡/速度/质量/成本策略排序；没有合格专业模型时，仅能回退到允许的通用模型；若也没有通用模型，返回既有“无合格候选”结果，不强行调用不匹配的专业模型。显式手工候选的复杂度档位仍有效；自动候选池不会凭模型名字猜测质量档位。领域标签由用户维护，不能代替真实模型能力验证。

例如 Harness 先请求法律分析、下一次请求数学推导，仍发送 `model=auto`，即可分别选择合格法律模型和数学模型。每次推理选型都基于当前上下文，应用要提供完整必要上下文。稳定会话 ID 不再固定整段对话：普通新步骤重新排序；但未完成的工具调用续轮沿用原模型，避免破坏工具上下文。工具续轮必须沿用 `X-VScheduler-Session-ID`（1–96 个 ASCII 字母、数字、下划线或连字符），按调用身份隔离、空闲 10 分钟到期。若原模型不可用/会话过期返回 409，缺少此头返回 422，由调用方明确重启工具轮。SSE 开始后不会拼接另一模型的响应。客户端只会重复请求 endpoint 并不等于已实现工具会话头转发，接入时需单独确认。

管理员可用下列两种 API 修改同一个 Auto 领域选择。最小 PATCH 仅改领域，不覆盖其他 Auto 配置；批量接口也接受同样的 auto/auto 目标，批内出现 Auto 时要求管理员。实际改变会递增 revision 并清除旧的会话选型缓存，工具回合进行中应避免修改全局配置。

```sh
curl --fail-with-body -X PATCH "$GATEWAY/api/v1/models" \
  -H "Authorization: Bearer $VOS_TOKEN" -H 'Content-Type: application/json' \
  -d '{"model":"auto","upstream_id":"auto","domains":["general","law","mathematics"]}'
curl --fail-with-body "$GATEWAY/api/v1/auto-routing" \
  -H "Authorization: Bearer $VOS_TOKEN" > auto-current.json
jq '.domains=["general","law","mathematics"]' auto-current.json > auto-next.json
curl --fail-with-body -X PUT "$GATEWAY/api/v1/auto-routing" \
  -H "Authorization: Bearer $VOS_TOKEN" -H 'Content-Type: application/json' \
  --data-binary @auto-next.json
curl --fail-with-body "$GATEWAY/api/v1/auto-routing/test" \
  -H "Authorization: Bearer $VOS_TOKEN" -H 'Content-Type: application/json' \
  -d '{"model":"auto","messages":[{"role":"user","content":"Review this legal contract"}],"max_tokens":256}'
```

GET/PUT `/api/v1/auto-routing` 和 GET `/api/v1/auto-routing/candidates` 仅管理员可用。PUT 先读取完整配置、保留 revision 和其他字段后修改提交，revision 冲突为 409，重新读取再编辑；省略 domains 保留原选择，[] 重置通用。目录候选返回 `models[].domains` 和顶层 `domain_catalog`。POST `/api/v1/auto-routing/test` 允许已验证的模型调用身份，返回 `classification.domains`、`domain_source`（rules/classifier/rules_fallback）、可空的 `domain_confidence`，以及任务、复杂度、实际模型和候选排除原因。`domain_not_configured` 表示不在允许领域，`domain_mismatch` 表示不匹配本步骤，`domain_general_fallback` 表示选用了通用回退。测试选型不执行回答模型，但启用模型分类器仍可能产生分类费用。普通和流式实际推理沿用 `/v1/chat/completions`、`/v1/messages`，请求 model=auto，不新增专业请求头。

---

## Model domains

Domains are multiple-selection classifications, independent of capabilities, protocols and scheduling. Existing models default to `general`. Built-in options include Law, Mathematics, Physics, Medicine, Chemistry, Biology, Engineering, Computing, Finance, Education and Humanities. General may be selected alongside specialist categories.

When adding a single model, selecting a provider's models or registering a service, use Applicable domains. For existing manual models choose Edit metadata; for managed/discovered models use Model settings → Applicable domains. Enter a New shared category name and click Add category; it is selected automatically and becomes reusable by other models. Categories are shared across this V-Scheduler instance: do not put private information in their names. A domain label is not certification of expertise and is consumed by Auto when matching the current step, without changing model capabilities or access permissions.

The internal base is `http://v-scheduler:8080`; the VOS same-origin base is `/api/com.ictrek.v-scheduler`. External clients use the installed host mapping (default 22888). Writes require a VOS user token. Personal/model inference Keys cannot modify metadata. Owners manage their models; administrators may manage other models.

GET `/api/v1/model-domains` returns `{domains:[{id,name,builtin}]}`. POST to the same path with `{name:"Patents"}` creates a category: 201 `{domain:{id,name,builtin:false},created:true}`. Names are trimmed and compared case-insensitively; duplicates return 200 and the existing ID. Use the stable `custom-...` ID in subsequent assignments, not the display name. Names contain 1–80 characters without control characters; up to 1000 custom categories are supported. There is currently no category rename/delete API.

```sh
curl --fail-with-body http://v-scheduler:8080/api/v1/model-domains \
  -H "Authorization: Bearer $VOS_TOKEN"
curl --fail-with-body -X POST http://v-scheduler:8080/api/v1/model-domains \
  -H "Authorization: Bearer $VOS_TOKEN" -H 'Content-Type: application/json' \
  -d '{"name":"Patents"}'
curl --fail-with-body -X PATCH http://v-scheduler:8080/api/v1/models \
  -H "Authorization: Bearer $VOS_TOKEN" -H 'Content-Type: application/json' \
  -d '{"upstream_id":"my-provider","model":"my-model","domains":["law","mathematics"]}'
```

PATCH `/api/v1/models` accepts domains alongside manual model metadata. A domains-only payload containing model/upstream_id/domains also works for managed/discovered models without changing their capabilities. POST `/api/v1/registrations` and manual provider creation/update accept top-level domains as the default for the submitted models; `models[].domains` overrides that default per model. Omission preserves saved annotations through provider refresh, heartbeat recovery and re-registration; `[]` explicitly resets to General. Null, unknown IDs or non-string entries return 400. A model may have up to 32 domains; duplicate IDs are removed. Recovery heartbeats never replace saved user edits with stale registration snapshots.

```json
{
  "service_id": "my-vllm",
  "protocol": "chat_completions",
  "base_url": "http://my-vllm:8000/v1",
  "domains": ["general"],
  "models": [{"id":"my-model","endpoints":["chat_completions"],"domains":["law","medicine"]}]
}
```

PATCH `/api/v1/models/domains` atomically replaces the domain selection of 1–200 targets. Each entry requires upstream_id and model (catalog ID or native ID), so same-name models on different providers remain distinct. Every target and permission is validated before committing. An unauthorized/missing target, invalid category or storage failure changes none. Success returns `{updated:2,domains:["law"]}`, where updated counts distinct targets.

```json
{
  "models": [
    {"upstream_id":"provider-a","model":"same-model"},
    {"upstream_id":"provider-b","model":"same-model"}
  ],
  "domains": ["law"]
}
```

GET `/api/v1/models` returns per-model domains and top-level domain_catalog. Real-model entries in GET `/v1/models` also include domains. Categories and annotations persist in the existing registry; no weight-directory migration or model-ID change is needed. Handle 401/403 as authentication/management permission errors, 400 as invalid input and 404 as an unavailable target. Storage errors return 500 and must not be treated as successful updates.

### Request and response reference

| Method and path | Required fields | Success |
| --- | --- | --- |
| GET `/api/v1/model-domains` | No body | 200: domains array containing id/name/builtin |
| POST `/api/v1/model-domains` | name: string | 201 new or 200 existing: domain object and created boolean |
| PATCH `/api/v1/models` | model, upstream_id, domains | 200: `{model:{...existing model fields,domains:[...]}}` |
| PATCH `/api/v1/models/domains` | models array, domains array | 200: `{updated:distinct target count,domains:[...]}` |

```sh
curl --fail-with-body -X PATCH http://v-scheduler:8080/api/v1/models/domains \
  -H "Authorization: Bearer $VOS_TOKEN" -H 'Content-Type: application/json' \
  -d '{"models":[{"upstream_id":"provider-a","model":"same-model"},{"upstream_id":"provider-b","model":"same-model"}],"domains":["law"]}'
```

An unknown category returns HTTP 400, error.code `INVALID_REQUEST` and error.message `unknown domain ID; create the category first`. Create the category and retry using its returned ID. Insufficient management access returns HTTP 403 / FORBIDDEN. The existing gateway error envelope remains unchanged; keep request_id for diagnostics without logging tokens. Domain writes require upstream_id; existing metadata-only requests keep their previous required-field rules. Catalogue reads follow gateway discovery authentication, including permitted inference Keys; writes still require VOS user/administrator identity.

Managed/discovered models allow domain editing without granting permission to rewrite their service capabilities/configuration. The domains extension in the unified `/v1/models` catalogue applies to requests without X-VRouter-Upstream; a pinned upstream's native `/models` response need not contain it. Administrators can assign domains to the Auto virtual entry; business-operation records are not domain-assignment targets.

### Built-in category IDs

| ID | Name |
| --- | --- |
| `general` | General |
| `law` | Law |
| `mathematics` | Mathematics |
| `physics` | Physics |
| `medicine` | Medicine |
| `chemistry` | Chemistry |
| `biology` | Biology |
| `engineering` | Engineering |
| `computing` | Computing |
| `finance` | Finance |
| `education` | Education |
| `humanities` | Humanities |

Domain fields in heartbeats are recovery-snapshot metadata. Ordinary heartbeats and recovery of known services retain persisted annotations and are not domain-edit operations; only a first full heartbeat creating an unknown service adopts snapshot domains. Edit existing models with PATCH /api/v1/models, the batch endpoint, or an explicit POST /api/v1/registrations. Built-in API names are canonical labels localized by the UI; custom names retain their author’s text.

### Auto: domain and complexity selection for each step

In Auto settings, select Applicable domains or create a shared category. Selecting only `general` leaves the domain pool unrestricted, preserving the default pool. Selecting specialties restricts candidates to models annotated with at least one selected domain; retaining `general` allows General fallback models. Visibility, protocol/tool/vision support, context limits, configured complexity tiers and resource admission still apply. Domain matching never grants execution permission.

Every request is classified again for its current step. Rules read the latest user message, or recent messages/tool names and arguments during a tool continuation; uncertainty yields General. Built-in keywords and custom category names provide heuristic matching. LLM and Jev/OpenAI Decisions/System One classifiers receive the domains used by currently visible candidates (up to 64 categories). Valid domain results with confidence at least 0.7 take precedence; missing, invalid or low-confidence domain answers fall back to rules. Existing classifiers returning only task/complexity remain compatible. Complete classifier failure/timeouts retain existing rule fallback and cloud-cost/permission controls.

Matching specialists rank ahead of General fallbacks, then the selected balanced/fast/quality/economy strategy applies. If no specialist is eligible, only an allowed General model can be used; if none exists, the existing no-eligible-candidate result applies. Explicit candidate complexity tiers remain enforced. The automatic pool does not infer quality tiers from model names. User-maintained labels do not certify actual model expertise.

For example, a Harness request for legal analysis followed by a mathematical derivation can both use `model=auto` and select different eligible specialists. Supply the context needed for each step. A stable session ID no longer pins the whole conversation: fresh steps rerank. Unfinished tool turns retain their model to preserve tool context. Tool continuations must forward the same `X-VScheduler-Session-ID` (1–96 ASCII letters, digits, underscores or hyphens); identity-isolated affinity expires after 10 idle minutes. An expired/unavailable session returns 409; a missing header returns 422. The caller must explicitly restart the tool turn. Models never switch midway through an SSE response. Repeated endpoint access alone does not establish tool-session header forwarding; verify the client integration separately.

Administrators can modify the same Auto domain selection through either API below. The minimal PATCH changes only domains. Batch assignment accepts the same auto/auto target; any batch containing Auto requires an administrator. Actual changes increment revision and clear previous selection-session caches, so avoid global configuration edits during an active tool turn.

```sh
curl --fail-with-body -X PATCH "$GATEWAY/api/v1/models" \
  -H "Authorization: Bearer $VOS_TOKEN" -H 'Content-Type: application/json' \
  -d '{"model":"auto","upstream_id":"auto","domains":["general","law","mathematics"]}'
curl --fail-with-body "$GATEWAY/api/v1/auto-routing" \
  -H "Authorization: Bearer $VOS_TOKEN" > auto-current.json
jq '.domains=["general","law","mathematics"]' auto-current.json > auto-next.json
curl --fail-with-body -X PUT "$GATEWAY/api/v1/auto-routing" \
  -H "Authorization: Bearer $VOS_TOKEN" -H 'Content-Type: application/json' \
  --data-binary @auto-next.json
curl --fail-with-body "$GATEWAY/api/v1/auto-routing/test" \
  -H "Authorization: Bearer $VOS_TOKEN" -H 'Content-Type: application/json' \
  -d '{"model":"auto","messages":[{"role":"user","content":"Review this legal contract"}],"max_tokens":256}'
```

GET/PUT `/api/v1/auto-routing` and GET `/api/v1/auto-routing/candidates` require an administrator. For PUT, read the full configuration first, retain revision and other fields, then submit changes. A revision conflict returns 409; reload before editing again. Omitting domains preserves the stored selection; [] resets General. The candidate catalog returns `models[].domains` and top-level `domain_catalog`. POST `/api/v1/auto-routing/test` accepts verified inference identities and returns `classification.domains`, `domain_source` (rules/classifier/rules_fallback), nullable `domain_confidence`, task, complexity, chosen model and candidate exclusions. `domain_not_configured` means outside the allowed domains; `domain_mismatch` means incompatible with this step; `domain_general_fallback` identifies a General fallback. Selection testing does not execute the answer model, but model-based classification may incur cost. Normal and streaming inference continue through `/v1/chat/completions` or `/v1/messages`, with model=auto and no new domain header.
