# Auto 自动选模型

Auto 在现有网关内选择真实模型，再走原有实例并发、队列、输入预算和资源许可。不下载模型，不改变管理员已批准的 direct/cloud/permit 策略。显式模型调用不变。对话专项策略支持 `/v1/chat/completions` 和 `/v1/messages`（JSON、函数工具和 SSE）。其他模型推理能力有各自的候选配置。OpenAI Chat Completions 与 Anthropic Messages 客户端都可使用 OpenAI 或 Anthropic 聊天上游，网关负责转换请求、JSON 响应和 SSE。跨协议请求使用可转换的字段。

Auto 选用 Ollama 时，Chat Completions 和 Messages 默认关闭隐式思考，让输出预算用于正文。Chat Completions 客户端可显式传入 `reasoning_effort` 使用模型支持的思考模式。

## 按推理能力配置 / Configure by inference capability

打开「Auto 自动选型 → 推理能力」，选择能力、勾选候选模型并保存。每种能力独立保存。候选留空时自动发现兼容的模型。指定候选后只在该名单中选择。请求使用原接口和原格式，将 `model` 填成 `auto`。例如 OCR 使用 `POST /v1/ocr`，请求为 `multipart/form-data`，包含 `model=auto` 和单个 `image`。图片、语音与流式请求仍按各自接口传输。查询式流式转写请求在查询参数传 `model=auto`。

Open **Auto routing → Inference capability**, choose the capability, select models and save. Each capability stores its own list. An empty list discovers all compatible models, while a populated list restricts selection to those entries. Send `model=auto` in the existing request format. For OCR, send a multipart `POST /v1/ocr` with `model=auto` and one `image`. Streaming transcription endpoints accept `model=auto` in their query string.

| 能力 / Capability | API suffix | 配置键 / Configuration key |
| --- | --- | --- |
| 对话 / Chat | `POST /v1/chat/completions`, `POST /v1/messages` | Existing `candidates` |
| 图片理解、工具调用、推理 / Image understanding, tool calls and reasoning | `POST /v1/chat/completions`, `POST /v1/messages` | `chat/vision`, `chat/tools`, `chat/reasoning` |
| 文本补全 / Text completion | `POST /v1/completions` | `completions` |
| Responses and context compaction | `POST /v1/responses`, `POST /v1/responses/compact` | `responses`, `responses/compact` |
| 向量和重排序 / Embeddings and reranking | `POST /v1/embeddings`, `POST /v1/rerank` | `embeddings`, `rerank` |
| 统一 OCR / Unified OCR | `POST /v1/ocr` | `ocr` |
| 图片和视频生成 / Image and video generation | `POST /v1/images/generations`, `POST /v1/images/edits`, `POST /v1/images/variations`, `POST /v1/videos/generations` | `images/generations`, `images/edits`, `images/variations`, `videos/generations` |
| 语音和音乐 / Audio and music | `POST /v1/audio/speech`, `POST /v1/audio/transcriptions`, `POST /v1/audio/translations`, `POST /v1/audio/music/generations` | `audio/speech`, `audio/transcriptions`, `audio/translations`, `audio/music/generations` |
| 流式转写 / Streaming transcription | `POST /v1/audio/streaming/transcriptions`, `GET /v1/audio/streaming/ws` | `audio/streaming/transcriptions`, `audio/streaming/ws` |
| 声纹 / Speaker recognition | `POST /v1/audio/speakers/identify`, `POST /v1/audio/speakers/verify`, `GET /v1/audio/speakers` | `audio/speakers/identify`, `audio/speakers/verify`, `audio/speakers` |
| 音色 / TTS voices | `GET /v1/audio/voices` | `audio/voices` |
| 审核、视频结构化和决策 / Moderation, video structure and decisions | `POST /v1/moderations`, `POST /v1/ml/video/structure`, `POST /v1/systemone`, `POST /v1/decisions` | `moderations`, `ml/video/structure`, `systemone`, `decisions` |
| ML Server 图片预测 / ML Server image prediction | `POST /v1/ml/predictions` | `ml/predictions/image_embedding`, `ml/predictions/face_recognition`, `ml/predictions/person_reid`, `ml/predictions/ocr` |

`POST /v1/ml/predictions` 使用 `model=auto` 时必须传 `X-VScheduler-Auto-Capability`，准确填写 `image_embedding`、`face_recognition`、`person_reid` 或 `ocr`。缺省、空值和其他值返回 422。统一 OCR 接口按 API 即可确定能力。异步任务轮询继续使用创建任务时的实际模型和上游。声纹库列表和验证使用查询参数或请求体中的 model=auto 时，若多个上游均可用，返回 422。请将该能力的候选限定在对应声纹库的同一上游。

For `POST /v1/ml/predictions`, Auto requires `X-VScheduler-Auto-Capability` with one exact value from `image_embedding`, `face_recognition`, `person_reid` and `ocr`. Missing, empty or unknown values return 422. Unified OCR determines the capability from the path. Poll async results with the model and upstream returned at creation. Auto speaker listing and verification return 422 if several upstreams match. Configure those capabilities with candidates from the upstream that owns the speaker registry.

对话附件、工具和推理也可分别设置候选。图片按消息内容识别，工具按工具声明或工具续轮识别，推理按任务分类或有效的 `reasoning_effort` 请求识别。同一次调用命中多项已配置能力时，取这些名单的交集。图片候选可填正整数 `image_tokens`（每张图片的预算，1–2,097,152），省略时沿用同一模型的对话预算。图片预算缺失或总请求超出候选上下文时，候选会被排除。推理列表只接受声明 thinking 能力或推理控制的聊天模型。

Set independent candidates for chat images, tools and reasoning. The gateway detects images in messages, tools in declarations or continuations, and reasoning from task classification or an explicit `reasoning_effort`. When a request matches several configured lists, it uses their intersection. An image target may define `image_tokens`, a per-image integer budget from 1 to 2,097,152. If omitted, the gateway uses that model's chat profile budget. A missing budget or a request larger than the candidate context excludes that candidate. Reasoning targets must declare thinking support or reasoning controls.

管理 API 仍使用原有基址（VOS 同源 `/api/com.ictrek.v-scheduler`、容器网 `http://v-scheduler:8080` 或宿主机配置端口）及管理员权限。用 `GET /api/v1/auto-routing/candidates` 读取 `capability_routes[]`（`id`、完整相对路径 `path`、`method` 和可空的 `prediction`）及每个模型的 `auto_endpoints[]` 和 `auto_capabilities[]`。读取 `GET /api/v1/auto-routing`，将 `capability_candidates`（键为上表配置键，值为最多 256 个 `{model,upstream_id}`，均为必填非空字符串）连同最新 `revision` 和其余配置提交到 `PUT /api/v1/auto-routing`。省略该对象保留已有配置，提交 `{}` 清除全部能力名单。空数组与未配置等效。未知能力、重复条目和不兼容模型返回 422，版本冲突返回 409。

Management uses the existing VOS same-origin prefix `/api/com.ictrek.v-scheduler`, container address `http://v-scheduler:8080`, or configured host port and requires administrative access. Read `GET /api/v1/auto-routing/candidates` for `capability_routes[]` with `id`, `path`, `method` and nullable `prediction`, plus each model's `auto_endpoints[]` and `auto_capabilities[]`. Read the latest configuration and revision with `GET /api/v1/auto-routing`. Submit the full configuration to `PUT /api/v1/auto-routing` with `capability_candidates`, mapping each key in the table to up to 256 objects with nonempty `model` and `upstream_id` strings. Omitting the field preserves saved lists. Send `{}` to clear all lists. An empty list behaves like an unset key. Unknown capabilities, duplicate entries and incompatible targets return 422. A stale revision returns 409.

```json
{"capability_candidates":{"ocr":[{"model":"paddle/pp-ocr-v5","upstream_id":"paddle"}]}}
```

非对话选型按接口能力、可见性、路由可用性、云端许可和资源策略过滤，再优先选取加权并发负载较低的候选。无可用候选返回 `503 TEMPORARILY_UNAVAILABLE`。成功响应通过 `X-VScheduler-Auto-Model` 和 `X-VScheduler-Auto-Decision-ID` 标识路由结果。请求可用 `X-VScheduler-Auto-Local-Only: true` 收紧为本地，不能与 `X-VRouter-Upstream` 同用。对话策略、会话粘性和试选 API 仍用于对话。

Other capabilities filter by endpoint compatibility, caller visibility, availability, cloud permission and resource policy. They prefer lower weighted in-flight load and return `503 TEMPORARILY_UNAVAILABLE` with no eligible candidate. `X-VScheduler-Auto-Model` and `X-VScheduler-Auto-Decision-ID` identify the route on successful responses. Set `X-VScheduler-Auto-Local-Only: true` to restrict routing to local models. Requests using Auto cannot set `X-VRouter-Upstream`. Chat routing policy, session affinity and the routing test API apply to chat.

## 界面配置

使用 VOS 管理员或网关管理员 Key 打开「Auto 自动选型」。在候选目录勾选模型，每条记录绑定 **qualified model + upstream_id**；同名模型的不同实例分别勾选。已选但暂时离线的条目保留，可移除，恢复发现后再次参与选型。普通调用者不能修改配置，也不能通过 Auto 使用别人的私有模型。

默认可在 `/v1/models` 发现 Auto。配置专用 Key 后，目录按 Auto 访问权限显示。默认策略为 `balanced`，分类使用本地 `rules`；候选留空时，自动使用调用者可见且可用的聊天模型，默认沿用 32768/4096 token 的保守输入输出配置，未知质量不作为硬性档位限制。自动候选不会绕过云端许可（默认关闭）、能力过滤或资源准入；没有合格候选时实际调用返回 503，Auto 仍可被发现。勾选候选后只使用指定候选，并执行以下档位约束。每个候选默认 `standard` 档位；根据实际任务评测设置 `simple`、`standard`、`complex`，不能单凭模型名字或参数量设置质量。复杂任务要求 complex，无合格模型时明确失败。可填写任务范围（空为全部）：`general,code,translation,summary,reasoning`。

配置真实服务的上下文和最大输出限制。Auto 使用 UTF-8 字节数加消息开销作为保守文本 token 上界；因此可能提前排除实际能装下的输入。支持图片还需要真实 `vision` 能力及管理员填写的每张图片 token 预算；该预算应覆盖后端允许的图片处理上限。工具、并行工具、结构化输出分别要求 `tools`、`parallel_tools`、`structured_output` 能力；未知不默认为支持。自动生成的通用元数据不证明这些特性可用。

四种策略均先满足任务档位与硬约束：

- balanced：满足最低档位后优先复用驻留、较低启动等待，再比较档位和费用。
- fast：优先较低的预计启动等待，再比较档位。
- quality：优先较高档位。
- economy：优先已知的较低预计 API 费用，未知价格排后；价格单位 USD/百万 token，显式 0 与未知不同。

启动等待目前是“未驻留装载估计 + inflight × 1 秒”的排序信号，不是实测 TTFT、队列期限或 SLA。冷启动估计可在界面调整。本地资源成本不等同 API 账单，不能将 economy 理解为免费或账单上限。

默认分类方式为本地规则，无额外模型、GPU 或外网依赖。不确定的普通请求走 standard，中文和英文的明确任务/复杂度信号影响档位；规则分类不保证回答质量。Auto 默认不允许云端回答：公开 DNS 域名及 cloud 上游需显式许可，短容器别名、私有 IP 属于本地范围。私有域名也保守归入云端范围；本地标记不能取代原有调度审批。

## 选择路由方式：不必运行分类模型

「路由方式」和 balanced/fast/quality/economy 排序策略分别配置。前者决定任务档位，后者在通过全部硬约束的候选中排序。

| classifier | 界面选项 | 分类资源与行为 |
|---|---|---|
| rules | 本地规则（默认） | 关键词、输入结构及长度规则；不运行模型 |
| request_type | 按请求类型 | `X-VScheduler-Auto-Task` 指定 general/code/translation/summary/reasoning，未指定则用文本规则识别类型；按 `request_type_tiers` 选择档位，不运行模型 |
| context_size | 按上下文大小 | 按完整输入的 UTF-8 保守 token 上界、输出上限和最大声明图片预算分档；不运行模型 |
| llm | 聊天模型分类器（本地／云端） | 从 V-Scheduler 已添加的 Chat Completions 模型选择；原有供应商 Key 留在网关 |
| systemone / jev | System One / Jev | 使用已发现的决策模型，支持本地 Ollama 或云端服务 |

请求类型默认档位：general/code/summary 为 standard、translation 为 simple、reasoning 为 complex；可在界面逐项修改。当前类型是 Chat Completions 内的任务类别，图片、工具及结构化输出继续按实际能力过滤；不会跨协议选择 ASR 等模型。同一轮工具续调须保持相同类型头及会话 ID。请求方给出的类型是路由提示，不能授予未勾选模型或计算权限。类型不保证难度，明确复杂请求应使用合适档位配置。

上下文策略使用 `context_simple_max_tokens=2048`、`context_standard_max_tokens=8192`，大于后者为 complex；必须满足 `512 <= simple < standard <= 2097152`。这是保守预算，不是模型 tokenizer 的精确计数。短输入可能仍是复杂任务；选择此策略表示只按长度分档，建议先评测。

纯规则、请求类型和上下文策略不需要选择分类模型，也不发送分类文本到外部。所有方式仍检查模型 endpoint、可见性、Local-Only、工具/图片能力、上下文、输出上限及资源准入。

聊天分类模式沿用 `jev_model` / `jev_upstream_id` 保存分类实例以兼容原 API：选择支持 Chat Completions 的真实模型即可，不需要支持 System One。外部模型必须单独开启 `allow_cloud_classifier=true`；这不等于允许云端回答。Local-Only 请求不调用云端分类器。本地聊天分类经过原有许可并在分类后卸载。云端分类使用外部算力，不占本机 GPU 预算；网关仍有并发限制。

聊天分类返回的 JSON 只接受枚举 task、complexity 及 0..1 confidence；无效输出、低置信度、超时、不可用均回退本地规则。聊天模型自报 confidence 不等于已校准的正确率，优先选轻量、稳定输出 JSON 的模型并评测业务样本。

例如按请求类型保存完整配置：

```bash
curl -fsS "$GATEWAY/api/v1/auto-routing" -H "Authorization: Bearer $VOS_TOKEN" > auto-config.json
jq '.classifier="request_type" | .request_type_tiers={general:"standard",code:"standard",translation:"simple",summary:"standard",reasoning:"complex"}' auto-config.json > auto-next.json
curl -fsS -X PUT "$GATEWAY/api/v1/auto-routing" -H "Authorization: Bearer $VOS_TOKEN" -H 'Content-Type: application/json' --data-binary @auto-next.json
curl -fsS "$GATEWAY/api/v1/auto-routing/test" -H "Authorization: Bearer $VOS_TOKEN" -H 'Content-Type: application/json' -H 'X-VScheduler-Auto-Task: translation' -d '{"model":"auto","messages":[{"role":"user","content":"Hello"}],"max_tokens":8}'
```

切换上下文策略时，在最新 GET 配置中设置 `classifier=context_size` 与两个上下文阈值。切换聊天分类时设置 `classifier=llm`、实际模型实例、云端分类许可及超时。每次都读取最新 revision 后完整 PUT；界面与 API 共用同一配置。

## 配置 API：勾选与命令使用同一份配置

以下接口均在网关 base 下：容器内 `http://v-scheduler:8080`；局域网 `http://<vos-host>:22888`（以安装端口为准）；同域 `/api/com.ictrek.v-scheduler`。不要使用模型管理的 `/model-hub` 前缀或控制器的 `38120` 管理端口。

```bash
GATEWAY=http://v-scheduler:8080
# VOS_TOKEN 使用获准的 VOS 管理员 token 或网关管理员 Key，勿写入仓库。
curl -fsS "$GATEWAY/api/v1/auto-routing/candidates" \
  -H "Authorization: Bearer $VOS_TOKEN"
curl -fsS "$GATEWAY/api/v1/auto-routing" \
  -H "Authorization: Bearer $VOS_TOKEN" > auto-config.json
```

`GET /api/v1/auto-routing/candidates` 返回 `models[]`，包括每个实例的 `qualified`、`upstream_id`、`capabilities`、`endpoints`、`protocol`。这是界面复选框的同一目录。`GET /api/v1/auto-routing` 返回当前完整配置。两个接口及写配置仅管理员可用；测试选型与推理允许已验证的普通模型调用身份，始终按该身份过滤候选。

编辑 `auto-config.json`，使用目录里的真实值。例如首次保存：

```json
{
  "revision": 0,
  "enabled": true,
  "policy": "balanced",
  "allow_cloud": false,
  "classifier": "rules",
  "candidates": [
    {
      "model": "registered/my-chat",
      "upstream_id": "registered-node-a",
      "tier": "complex",
      "tasks": [],
      "context_tokens": 32768,
      "max_output_tokens": 4096,
      "image_tokens": null,
      "input_price": null,
      "output_price": null,
      "cold_start_ms": 10000
    }
  ]
}
```

```bash
curl -fsS -X PUT "$GATEWAY/api/v1/auto-routing" \
  -H "Authorization: Bearer $VOS_TOKEN" -H 'Content-Type: application/json' \
  --data-binary @auto-config.json
```

**PUT 完整替换配置**，未勾选的候选不再参与；省略字段恢复默认。`revision` 必须来自最新 GET，成功后递增，冲突返回 409。空候选表示自动候选池。`enabled` 为旧客户端兼容字段，读取和保存时均返回 true，不再控制模型发现或调用；旧配置中的 false 也不会禁用 Auto。未知候选、重复模型实例、错误字段或类型返回 422。暂时离线的原有候选可保留；新候选必须已发现且支持聊天。配置保存在原网关状态文件，重启后保留，更新失败不会替换内存中的有效配置。

## 测试选型和真实推理

模型列表与原有「试聊」也会展示可用的 `auto`；它没有可单独配置的直接放行或资源预算，预算属于最终真实模型。

界面保存后，输入 Chat Completions JSON，点击「测试选型」查看结果、分类来源、是否回退与每个可见候选的过滤原因；点击「实际调用」会真正执行。可开启流式。测试选型与实际请求共享选型函数，但测试不会占用回答模型的 permit 或创建会话绑定；运行状态变化可能导致下一次实际调用选择不同模型。

```bash
curl -fsS "$GATEWAY/api/v1/auto-routing/test" \
  -H "Authorization: Bearer $VOS_TOKEN" -H 'Content-Type: application/json' \
  -d '{"model":"auto","messages":[{"role":"user","content":"分析这段代码的并发错误"}],"max_tokens":256}'

curl -i "$GATEWAY/v1/chat/completions" \
  -H "Authorization: Bearer $VOS_TOKEN" -H 'Content-Type: application/json' \
  -H 'X-VScheduler-Auto-Policy: balanced' \
  -H 'X-VScheduler-Auto-Local-Only: true' \
  -H 'X-VScheduler-Queue-Wait-Seconds: 120' \
  -d '{"model":"auto","messages":[{"role":"user","content":"总结这段文字：……"}],"max_tokens":256,"stream":false}'
```

测试成功返回 `resolved_model`、`upstream_id`、`classification`、`candidates`、`reason`、`revision` 和决策 `id`。无合格候选时测试返回 200、空 `resolved_model` 和过滤原因，实际调用返回 503。`candidates` 不包含该调用者不可见的私有模型。

实际响应头 `X-VScheduler-Auto-Model` 是选择的 qualified ID，`X-VScheduler-Auto-Decision-ID` 可与统计中 `auto_routing` 记录关联。响应体保留上游模型名和正常 Chat/SSE 协议，不改写成决策 JSON。缺少输出上限时注入 `max_tokens=1024`；同时设置两种输出上限或 `n!=1` 会被拒绝。实际输入仍受后端预算校验。

`X-VScheduler-Auto-Policy` 可选 balanced/fast/quality/economy。`X-VScheduler-Auto-Local-Only: true` 只收紧策略，同时禁用本次云端分类（本地 System One 分类仍可使用）。请求不能放宽管理员的云端限制。`auto` 与 `X-VRouter-Upstream` 冲突返回 400。Auto 不会因为资源不足自动调用未勾选的云端模型，也不自动重放失败或已经输出的请求。

## System One 可选分类：本地 Ollama 或云端 Jev

默认 `classifier=rules`，无需额外模型。选择 `classifier=systemone` 后，可从已发现的 `systemone` 模型中选择分类器；旧 `classifier=jev` 继续兼容。API 字段沿用 `jev_model` 和 `jev_upstream_id`，二者仍绑定真实 qualified ID 和实例。

### 本地 Ollama

需要支持该模型版本的原生 Ollama 镜像；例如 `tev1:0.8b` 的当前清单要求 Ollama 至少 0.40.4。更新后在「模型仓库」下载 `tev1:0.8b`，等待模型发现和资源绑定就绪，确认 `/api/show` 声明 `decision`，网关目录声明 `systemone`。Tev1、Nimble 是兼容 Jev API 的独立本地模型，不是 Jev 官方权重；中文准确率、质量与置信阈值须单独评测。

在 Auto 分类方式选择「System One 本地／云端分类器」，选择该本地决策模型。无需启用云端分类许可；建议先使用 30000 毫秒超时（含加载及资源准入），允许范围 100..120000。分类模型只参与决策，不得勾作聊天回答候选。模型仓库手动启动此类模型时也按真实 `systemone` 能力预热，不伪造聊天请求；停止仍核对原生卸载。

```json
{
  "classifier": "systemone",
  "jev_model": "v-scheduler/ollama-qa/tev1:0.8b",
  "jev_upstream_id": "v-scheduler/ollama-qa",
  "allow_cloud_classifier": false,
  "classifier_timeout_ms": 30000
}
```

这是完整配置的字段片段，合并到最新 GET 配置后 PUT，不可用此片段覆盖候选配置。本地分类经过原有 permit 和队列，分类后卸载并核验资源释放，再准入回答模型，避免分类器常驻阻塞同一 GPU 的回答模型。`X-VScheduler-Auto-Local-Only=true` 允许该本地分类器，仍禁止云端分类和云端回答。决策来源显示 `local_systemone`。

### 云端 Jev 与 OpenRouter

可添加 `typesafe` 协议上游：官方 Base URL `https://api.typesafe.ai/v1`；已有 OpenRouter Key 可使用 `https://openrouter.ai/api/v1`，手动选择模型 `typesafe/jev-1.14`。OpenRouter 的普通模型目录可能不列出决策模型，可在添加上游时明确指定 `models:["typesafe/jev-1.14"]`；以原生 `/systemone` 实际调用确认，不要把 `typesafe/jev-router` 聊天路由产品当作本分类器。

配置真实目录中的 `jev_model`、`jev_upstream_id`，启用 `allow_cloud_classifier=true`。默认建议 1000 毫秒，跨境网络可在有界范围内调整；本次实测使用 5000 毫秒。云端回答开关与云端分类开关独立。网关复用已保存的上游 Key，Auto 配置不复制 Key；本地限定请求不会调用云端分类器。决策来源显示 `jev`。

#### OpenAI Decisions

在「模型与上游」添加云端上游，选择 **OpenAI Decisions**，Base URL 填 `https://api.openai.com/v1`，使用有 Decisions API 权限的 OpenAI API Key。模型选择 `gpt-6-luna`，也可手动填写。模型目录显示 `decision`（决策）能力和 `decisions`、`systemone` 两个接口。

在 Auto 选择「System One 本地／云端分类器」，选该上游的模型实例并开启「允许云端分类」。配置 API 使用 `classifier=systemone`，在 `jev_model` 和 `jev_upstream_id` 填已注册的模型完整 ID 和实例 ID，再设置 `allow_cloud_classifier=true`。可先将 `classifier_timeout_ms` 设为 5000，再按实际网络延迟调整。Auto 通过一次原生请求提交任务类型和复杂度两个 `choice` 问题，按名称读取结果，取两项置信度的最小值。缺失、拒答、无效选项、置信度低于 0.7 或调用超时会回退本地规则。成功时分类来源显示 `openai_decisions`。Local-Only 请求跳过云端分类。

可直接调用网关 `POST /v1/decisions`，传入已注册的模型完整 ID、OpenAI 格式的 `input` 和 `questions` 数组，取得原生 `answers` 数组。使用 `POST /v1/systemone` 访问同一个 OpenAI 模型时，网关转换文本 `choice` 请求并按名称返回 `answers` 对象。原生 `predicate`、`score` 或图像输入请用 `/v1/decisions`。两种入口均为非流式。

```json
{
  "model": "<已注册的 OpenAI Decisions 模型完整 ID>",
  "input": "请排查这段程序里的线程死锁",
  "questions": [
    {
      "name": "task",
      "type": "choice",
      "instructions": "判断任务类型",
      "choices": [
        {"value": "code", "description": "代码和调试"},
        {"value": "general", "description": "普通问答"}
      ]
    }
  ]
}
```

[OpenAI Decisions 官方接口](https://developers.openai.com/api/docs/guides/decisions)


分类仅判断 task 与 complexity，不能指定 URL 或授予权限。最多截取最近 5 条消息建立独立分类视图，超过 16000 UTF-8 字节回退规则，原回答输入不变。分类请求不携带用户的调度控制头，不递归 Auto；全局最多 2 个并发分类。失败、超时、忙碌、无权限或 complexity confidence <0.7 时回退规则，并冷却 30 秒。该阈值是起始配置，不代表回答正确率。

**测试选型会实际运行可选分类器**：本地模型消耗本地算力；云端模型会发送分类文本并可能计费。测试不会运行回答模型。统计独立记录分类请求 token，并在回答的 `auto_routing.classification` 中关联决策；尚不提供账单总额保证。云端 Jev 经 OpenRouter 的真实分类、异常回退、超时恢复和本地回答 JSON/SSE 已验证。

## 会话与边界

多轮使用稳定的 `X-VScheduler-Session-ID`（1..96 位 ASCII 字母、数字、`_`、`-`）。绑定按用户/应用隔离，空闲 10 分钟过期，最多保留 512 条，不落盘。普通新步骤按当前领域、复杂度和策略重新排序；仅当原模型仍是首选或处于未完成工具续轮时沿用。

工具结果继续调用 Auto 时必须带原 session ID。若原模型不可用、权限/能力不再满足或会话过期，返回 409，要求调用方明确重启工具轮次，不把工具结果静默交给另一个模型。没有 session ID 的工具续轮返回 422。SSE 已开始后绝不拼接另一个模型的响应。

首期不路由 embedding、rerank、图片/视频/音频生成、异步任务或带供应商持久会话资源的 API；向量索引必须固定 embedding 模型。尚无在线 bandit、自学习质量评分、TTFT 预测和自动质量重试，档位与价格来自管理员配置，候选效果须通过实际业务样本验证。

自动候选池的排序指标相同时，使用已核验绑定中的原生权重大小优先选择占用较小的模型，未知大小后置；不根据模型名称猜测规模，不改变手工候选的排序或能力档位，也不绕过实际资源准入。

## 从模型卡片或 API 配置 Auto

「模型与上游」中的 Auto 是内置虚拟路由，不进行独立上游发现；卡片的「配置候选与策略」打开「高级管理 → Auto 自动选型」。`GET /api/v1/models` 中的 Auto 条目提供 `configuration_url` 与 `candidates_url`，供管理客户端定位配置接口。修改配置须使用管理员身份。

保留完整现有配置，只切回默认自动候选与均衡规则策略：

```bash
GATEWAY=http://v-scheduler:8080
curl -fsS "$GATEWAY/api/v1/auto-routing" -H "Authorization: Bearer $VOS_TOKEN" > auto-current.json
jq '.candidates=[] | .policy="balanced" | .classifier="rules"' auto-current.json > auto-config.json
curl -fsS -X PUT "$GATEWAY/api/v1/auto-routing" -H "Authorization: Bearer $VOS_TOKEN" -H 'Content-Type: application/json' --data-binary @auto-config.json
```

限定模型时，从 `GET /api/v1/auto-routing/candidates` 获取真实 `qualified` 和 `upstream_id`，写入 `candidates`；同名模型的不同上游实例可以分别配置。OpenAI Decisions 在界面选择「结构化决策分类器（OpenAI Decisions／System One）」，API 仍使用 `classifier=systemone`，不新增不兼容的枚举值：设置 `jev_model` 为已发现的完整决策模型 ID、`jev_upstream_id` 为对应实例 ID，云端分类另设 `allow_cloud_classifier=true`。Jev 同样支持 `systemone`，原 `classifier=jev` 保持兼容。回答候选与分类模型分别配置；分类模型不会自动成为回答候选。


领域多选、共享分类及每步专业匹配的完整 UI/API、回退规则与工具会话边界见 [模型适用领域](model-domains.md#auto-按步骤选择领域与复杂度)。

## Auto access key / Auto 专用 Key

管理员打开「高级管理 → Auto 自动选型 → Auto 访问 Key」。可生成多把具名 Key、设置有效期并逐把撤销。生成或设置后，复制弹窗内的 Base URL、API Key 和模型 ID `auto` 到 OpenAI 兼容客户端。设置后匿名调用返回 401，其他模型专用 Key 调用返回 403。VOS 登录、个人 Key 和现有获准应用身份仍按各自权限使用 Auto。Auto 专用 Key 仅在公开候选中选型，仍受云端许可、候选设置和资源准入限制；无合格候选返回 503。公开模型原有直连规则保持适用。

Open **Advanced management → Auto routing → Auto access key** as a VOS administrator. Create multiple named keys, choose an expiry, and revoke them individually. Copy the Base URL, API key, and model ID `auto` into an OpenAI-compatible client. With a key configured, anonymous Auto calls return 401 and other model keys receive 403. Signed-in VOS users, personal keys, and existing authorized application identities keep their existing Auto permissions. The Auto key only routes to public candidates, subject to cloud permission, candidate policy, and resource admission. No eligible candidate returns 503. Existing direct access to public models still applies.

`PUT /api/v1/models/access-key` uses the existing endpoint, base URLs and response envelope, with `upstream_id="auto"` and `model="auto"`. `access_key=true` generates and returns `model_access_keys[].api_key` once, a 16–512 character ASCII graphic string sets a custom key without echoing it, and `null` revokes the legacy key. Responses identify the target as `model="auto/auto"` and use `key:null` for revocation. A current VOS administrator is required (401 missing/invalid authentication, 403 insufficient privilege); invalid input returns 422 and reusing a personal, other model, or revoked key returns 409. Identity verification or storage failures use the existing error contract. Only the administrator who owns the active key can see its metadata in their personal key list. Disabled, deleted, or demoted issuers cannot authenticate using that key. Any current VOS administrator can list and individually revoke Auto keys using GET and DELETE /api/v1/models/access-key, or create named keys with POST. Anonymous Auto access resumes after the last active Auto key is revoked or expires.

`GET /v1/models` and `GET /api/v1/models` include Auto only for callers that can use it. Management catalog results expose `upstream_id="auto"` and the `visibility_manageable` boolean. `POST /v1/chat/completions` and `POST /v1/messages` use `model="auto"` with `Authorization: Bearer $AUTO_KEY` or Anthropic `x-api-key: $AUTO_KEY`, respectively. Request/response payloads, routing headers, and streaming behavior are unchanged. See **API Documentation → Model and gateway API → Create a named model access key** for the shared schemas.

使用现有 `PUT /api/v1/models/access-key`，请求中的 `upstream_id` 和 `model` 均填 `auto`，响应中的内部模型标识为 `auto/auto`。仅当前 VOS 管理员可修改。生成用 `true`，自定义用 16–512 个不含空格的可打印 ASCII 字符，撤销用 `null`。自动生成的 Key 只在当次响应返回，传入的自定义 Key 不回显。撤销返回 `key:null` 并恢复匿名调用。旧 Key 不再通过 Auto 认证。禁用、删除或降权签发账号后，该 Key 无法通过认证。其他管理员仍可替换或撤销。错误和响应字段沿用「API 文档 → 模型与网关 API → 设置、轮换或撤销模型 Key」。配置后，无调用权限时两套模型目录都隐藏 Auto；Chat Completions 和 Messages 的请求格式、流式和路由参数保持一致。

```sh
curl -fsS -X PUT "$GATEWAY/api/v1/models/access-key" \
  -H "Authorization: Bearer $VOS_TOKEN" -H 'Content-Type: application/json' \
  -d '{"upstream_id":"auto","model":"auto","access_key":true}'

curl -fsS "$GATEWAY/v1/chat/completions" \
  -H "Authorization: Bearer $AUTO_KEY" -H 'Content-Type: application/json' \
  -d '{"model":"auto","messages":[{"role":"user","content":"Hello"}]}'
```
