<script setup lang="ts">
import {ref,onMounted} from 'vue'
import {request} from './modelhub/client'
const endpoints=ref<any[]>([])
const locationHost=location.hostname||'<vos-host>'
onMounted(async()=>{try{endpoints.value=(await request('/api/v1/integration')).endpoints}catch{}})
defineProps<{t:(value:string)=>string}>()
const guide = ref<HTMLElement>()
const contents = [
  ['addresses','接入地址'], ['keys','API Key 设置与修改'], ['key-responses','模型 Key 的请求与响应'], ['deepseek','DeepSeek Flash 调用'], ['auto','Auto 自动选型'],
  ['providers','模型与上游'], ['anthropic-auth','Anthropic 上游鉴权'], ['register','模型注册 API 与自动能力识别'],
  ['scheduling','注册调度模式与直接放行'], ['reference','完整 API 索引与错误处理'], ['nodes','节点注册与资源查询'], ['application-backends','为接入应用指定执行节点'], ['remote-ollama','分节点后端'], ['lifecycle','节点、应用、预算与停止的统一流程'],
  ['controls','计算启动与停止 API'], ['queue','推理等待队列'],
  ['residency','模型驻留与卸载'], ['diagnostics','诊断日志'],
]
function jump(id: string) {
  const section = guide.value?.querySelector<HTMLElement>(`#integration-${id}`)
  section?.focus({preventScroll:true})
  section?.scrollIntoView({block:'start'})
}
const keyExamples = `# VOS_TOKEN is your signed-in VOS account token.
GATEWAY=http://<vos-host>:22888
# Create a personal key (returned once), list and revoke.
curl -fsS "$GATEWAY/api/v1/api-keys" -H "Authorization: Bearer $VOS_TOKEN" -H 'Content-Type: application/json' -d '{"name":"External Agent","expires_in_days":0}'
curl -fsS "$GATEWAY/api/v1/api-keys" -H "Authorization: Bearer $VOS_TOKEN"
curl -fsS -X DELETE "$GATEWAY/api/v1/api-keys/KEY_ID" -H "Authorization: Bearer $VOS_TOKEN"
# Generate / replace an existing model's access key. To revoke, use null.
curl -fsS -X PUT "$GATEWAY/api/v1/models/access-key" -H "Authorization: Bearer $VOS_TOKEN" -H 'Content-Type: application/json' -d '{"upstream_id":"deepseek","model":"api.deepseek.com/deepseek-flash","access_key":true}'
# External agent: use its KEY only; no VOS token required.
curl -fsS "$GATEWAY/v1/chat/completions" -H "Authorization: Bearer $KEY" -H 'Content-Type: application/json' -d '{"model":"api.deepseek.com/deepseek-flash","max_tokens":128,"messages":[{"role":"user","content":"Hello"}]}'
curl -fsS "$GATEWAY/v1/messages" -H "x-api-key: $KEY" -H 'anthropic-version: 2023-06-01' -H 'Content-Type: application/json' -d '{"model":"api.deepseek.com/deepseek-flash","max_tokens":128,"messages":[{"role":"user","content":"Hello"}]}'`
const modelKeyResponses = "# PUT /api/v1/models/access-key\n# Authorization: Bearer $VOS_TOKEN (owner or administrator)\n# Rotate the legacy model access key:\n{\n  \"upstream_id\": \"deepseek\",\n  \"model\": \"api.deepseek.com/deepseek-flash\",\n  \"access_key\": true\n}\n# HTTP 200 — example placeholders, not usable secrets:\n{\n  \"model_access_keys\": [\n    {\n      \"model\": \"deepseek/deepseek-flash\",\n      \"key\": {\n        \"id\": \"<key-id>\",\n        \"name\": \"Model: deepseek/deepseek-flash\",\n        \"prefix\": \"vs-key-<prefix>\",\n        \"models\": [\n          \"deepseek/deepseek-flash\"\n        ],\n        \"created_at\": \"<UTC timestamp>\",\n        \"expires_at\": null,\n        \"revoked_at\": null,\n        \"active\": true\n      },\n      \"api_key\": \"vs-key-<complete-generated-key-returned-once>\"\n    }\n  ]\n}\n# Set your own key (16..512 printable non-space ASCII characters):\n{\n  \"upstream_id\": \"deepseek\",\n  \"model\": \"api.deepseek.com/deepseek-flash\",\n  \"access_key\": \"<your-own-strong-model-key>\"\n}\n# HTTP 200 — metadata only; no api_key field:\n{\n  \"model_access_keys\": [\n    {\n      \"model\": \"deepseek/deepseek-flash\",\n      \"key\": {\n        \"id\": \"<key-id>\",\n        \"name\": \"Model: deepseek/deepseek-flash\",\n        \"prefix\": \"custom-<hash-prefix>\",\n        \"models\": [\n          \"deepseek/deepseek-flash\"\n        ],\n        \"created_at\": \"<UTC timestamp>\",\n        \"expires_at\": null,\n        \"revoked_at\": null,\n        \"active\": true\n      }\n    }\n  ]\n}\n# Revoke:\n{\n  \"upstream_id\": \"deepseek\",\n  \"model\": \"api.deepseek.com/deepseek-flash\",\n  \"access_key\": null\n}\n# HTTP 200:\n{\n  \"model_access_keys\": [\n    {\n      \"model\": \"deepseek/deepseek-flash\",\n      \"key\": null\n    }\n  ]\n}\n# Query owner metadata (never retrieves complete keys):\ncurl -fsS \"$GATEWAY/api/v1/api-keys\" -H \"Authorization: Bearer $VOS_TOKEN\"\n# Model registration uses the same response entries for access_key/model_access_keys.\n"
const registrationKeys = `curl -fsS "$GATEWAY/api/v1/registrations" -H "Authorization: Bearer $VOS_TOKEN" -H 'Content-Type: application/json' -d '{"service_id":"my-infer","base_url":"http://my-infer:8000/v1","protocol":"chat_completions","visibility":"private","models":[{"id":"chat-a","endpoints":["chat_completions"]}],"access_key":true,"heartbeat_timeout_seconds":90}'
# Per-model override for multiple submitted models:
# "model_access_keys":{"chat-a":"your-strong-model-access-key","chat-b":true}
# Existing models: PUT /api/v1/models/access-key
# {"upstream_id":"registered-my-infer","model":"registered/chat-a","access_key":"replacement-secret-at-least-16-chars"}`
const deepseekSetup = `GATEWAY=http://v-scheduler:8080
MODEL=api.deepseek.com/deepseek-flash
BODY='{"model":"'$MODEL'","messages":[{"role":"user","content":"Say hello."}],"max_tokens":128}'
# Check the VOS identity and model ID (private or authenticated public access).
curl -fsS "$GATEWAY/api/v1/auth/me" -H "Authorization: Bearer $VOS_TOKEN"
curl -fsS "$GATEWAY/v1/models" -H "Authorization: Bearer $VOS_TOKEN"`
const deepseekPrivate = `# OpenAI
curl -fsS "$GATEWAY/v1/chat/completions" -H "Authorization: Bearer $VOS_TOKEN" -H 'Content-Type: application/json' -d "$BODY"
# Anthropic
curl -fsS "$GATEWAY/v1/messages" -H "x-api-key: $VOS_TOKEN" -H 'anthropic-version: 2023-06-01' -H 'Content-Type: application/json' -d "$BODY"`
const deepseekPublic = `# OpenAI
curl -fsS "$GATEWAY/v1/chat/completions" -H 'Content-Type: application/json' -d "$BODY"
# Anthropic
curl -fsS "$GATEWAY/v1/messages" -H 'anthropic-version: 2023-06-01' -H 'Content-Type: application/json' -d "$BODY"`
const nodeCommands = `SCHEDULER=http://v-scheduler:38120/api/v1
NODE=compute-a
curl -fsS "$SCHEDULER/enrollments" -H "Authorization: Bearer $ADMIN_TOKEN" -H 'Content-Type: application/json' -d '{"node_id":"compute-a"}'
curl -fsS "$SCHEDULER/workers/register" -H "Authorization: Bearer $ENROLLMENT_TOKEN" -H 'Content-Type: application/json' --data-binary @registration.json
curl -fsS "$SCHEDULER/workers/$NODE/executors" -H "Authorization: Bearer $WORKER_TOKEN" -H 'Content-Type: application/json' --data-binary @executors.json
curl -fsS "$SCHEDULER/workers/$NODE/heartbeat" -H "Authorization: Bearer $WORKER_TOKEN" -H 'Content-Type: application/json' --data-binary @heartbeat.json
curl -fsS "$SCHEDULER/workers/$NODE/resources" -H "Authorization: Bearer $WORKER_TOKEN"`
const executorExample = JSON.stringify({executors:[{id:'demo-infer',node_id:'compute-a',app_id:'demo-app',contract_version:'1',task_type:'model.infer',resources:{cpu_millicores:1000,memory_mib:1024,gpu_slots:0,gpu_memory_mib:0},upstream_urls:['http://demo-infer:8000/v1']}]},null,2)
const backendDeployment = JSON.stringify({
  request_key:'worker-on-node-a',
  target:{kind:'ssh',id:'node-a',profile:'dgx-spark'},
  image:'registry.example.com/team/worker:spark-v1',
  container_port:8080,
  config:{mode:'application-backend-v1',profile:'dgx-spark'},
},null,2)
const backendRegistration = JSON.stringify({model_id:'example-model',transfer_id:'<verified-transfer-id>',budget:{cpu_millicores:2000,memory_mib:3072}},null,2)
const backendTask = JSON.stringify({
  protocol_version:1,
  app_task_id:'example-request-1',
  executor:{id:'<registered-executor-id>',contract_version:'1',task_type:'example.infer'},
  parameters:{},
},null,2)
const anthropicExamples=`GATEWAY=http://v-scheduler:8080
# x-api-key: V-Scheduler gateway key
# AUTO: JSON response
curl -fsS "$GATEWAY/v1/messages" -H "x-api-key: $GATEWAY_KEY" -H 'anthropic-version: 2023-06-01' -H 'Content-Type: application/json' -d '{"model":"auto","max_tokens":64,"messages":[{"role":"user","content":"Say hello."}]}'
# AUTO: streaming
curl -fsSN "$GATEWAY/v1/messages" -H "x-api-key: $GATEWAY_KEY" -H 'anthropic-version: 2023-06-01' -H 'Content-Type: application/json' -d '{"model":"auto","max_tokens":64,"stream":true,"messages":[{"role":"user","content":"Say hello."}]}'
# Explicit model: use its qualified ID from /api/v1/models
curl -fsS "$GATEWAY/v1/messages" -H "x-api-key: $GATEWAY_KEY" -H 'anthropic-version: 2023-06-01' -H 'Content-Type: application/json' -d '{"model":"api.deepseek.com/deepseek-flash","max_tokens":64,"messages":[{"role":"user","content":"Say hello."}]}'
# The same model ID via OpenAI Chat Completions
curl -fsS "$GATEWAY/v1/chat/completions" -H "Authorization: Bearer $GATEWAY_KEY" -H 'Content-Type: application/json' -d '{"model":"api.deepseek.com/deepseek-flash","max_tokens":64,"messages":[{"role":"user","content":"Say hello."}]}'`
const autoExamples=`# GATEWAY: http://v-scheduler:8080
# VOS_TOKEN: VOS administrator account token (not an inference API key)
curl -fsS "$GATEWAY/api/v1/auto-routing/candidates" -H "Authorization: Bearer $VOS_TOKEN"
curl -fsS "$GATEWAY/api/v1/auto-routing" -H "Authorization: Bearer $VOS_TOKEN" > auto-config.json
# Edit candidates (model + upstream_id), tiers and policy; keep current revision.
curl -fsS -X PUT "$GATEWAY/api/v1/auto-routing" -H "Authorization: Bearer $VOS_TOKEN" -H 'Content-Type: application/json' --data-binary @auto-config.json
curl -fsS "$GATEWAY/api/v1/auto-routing/test" -H "Authorization: Bearer $VOS_TOKEN" -H 'Content-Type: application/json' -d '{"model":"auto","messages":[{"role":"user","content":"Summarize this text"}],"max_tokens":256}'
curl -i "$GATEWAY/v1/chat/completions" -H "Authorization: Bearer $VOS_TOKEN" -H 'Content-Type: application/json' -H 'X-VScheduler-Auto-Local-Only: true' -d '{"model":"auto","messages":[{"role":"user","content":"Hello"}],"max_tokens":256}'`

</script>
<template>
 <article ref="guide" class="integration-guide panel">
  <h2>{{t('应用接入')}}</h2>
  <nav class="guide-contents" :aria-label="t('快速跳转')">
   <strong>{{t('快速跳转')}}</strong>
   <ul><li v-for="[id,label] in contents" :key="id"><button type="button" class="quiet" @click="jump(id)">{{t(label)}}</button></li></ul>
  </nav>
  <h3 id="integration-addresses" tabindex="-1">{{t('接入地址')}}</h3>
  <p>{{t('模型客户端继续使用网关 API；调度管理使用独立前缀。')}}</p>
  <p>{{t('网关使用 v-scheduler:8080，调度使用 v-scheduler:38120，模型管理使用 v-scheduler-node-backend:6005。原 v-scheduler:6005 和 Ollama 三个角色的旧地址可继续调用。')}}</p>
  <div class="endpoint-table"><table><thead><tr><th>{{t('用途')}}</th><th>{{t('正式 host alias : 内部端口')}}</th><th>{{t('兼容别名')}}</th><th>{{t('宿主机地址 : 映射端口')}}</th></tr></thead><tbody><tr v-for="endpoint in endpoints" :key="endpoint.name"><td>{{endpoint.name}}</td><td><code>{{endpoint.internal}}{{endpoint.path}}</code></td><td><div v-for="alias in endpoint.aliases||[]" :key="alias"><code>{{alias}}</code></div><div v-for="alias in endpoint.compatibility_aliases||[]" :key="alias">{{t('兼容')}}：<code>{{alias}}</code></div><span v-if="!endpoint.aliases?.length&&!endpoint.compatibility_aliases?.length">—</span></td><td><code>http://{{locationHost}}:{{endpoint.host_port}}{{endpoint.path}}</code></td></tr></tbody></table></div>
  <p>{{t('端口显示当前安装配置。模型管理 API、选定权重文件下载及三个 Ollama 接口的详细说明见「模型管理 API」。')}}</p>
  <p>{{t('正式别名由当前 V-Scheduler 安装声明；兼容别名仅供旧客户端使用。新应用优先使用正式别名；与旧 V-Router 共存时不要向兼容别名发送私有凭据。所有别名均指向现有容器，不新增服务。')}}</p>
  <h3>{{t('本地与云端模型')}}</h3>
  <p>{{t('本地和纳管远端模型先取得资源许可；云端供应商模型不占本地资源预约。资源忙时遵守重试提示，不能绕过网关直接启动同一次计算。')}}</p>
  <h3 id="integration-keys" tabindex="-1">{{t('API Key 设置与修改')}}</h3>
  <p>{{t('在顶栏「API Key → 个人 Key」管理本人凭据。在「模型与上游 → 模型访问 Key」管理所选模型的凭据。两处都可命名、设置有效期、生成多把 Key 并按行撤销。复制生成结果中的 Base URL、Key 和模型 ID。完整 Key 只显示一次。')}}</p>
  <p>{{t('从远程入口打开时，将 Base URL 的主机名改成客户端可访问的 VOS 局域网地址。')}}</p>
  <p>{{t('个人 Key 继承所属 VOS 用户的模型权限；模型专用 Key 仅授权指定模型。两者只允许推理和模型发现。创建、设置与撤销 Key 使用 VOS 账户 token，不能使用另一把 Key 代替。VOS 用户鉴权继续支持，不需要同时发送 token 和 Key。')}}</p>
  <p>{{t('public 模型接受无 Key、有效 Key 或任意填写的 Key；无效凭据仅获得匿名公开权限，不能访问 private 模型。private 模型需要有权限的 VOS 账户、个人 Key 或该模型的专用 Key。切换 public/private 不会修改已有 Key。')}}</p>
  <pre>{{keyExamples}}</pre>
  <p>{{t('管理员可在「高级管理 → Auto 自动选型 → Auto 访问 Key」管理专用 Key。客户端填写模型 ID auto。可复用 PUT /api/v1/models/access-key，将 upstream_id 和 model 都填 auto。')}}</p>
  <h4 id="integration-key-responses" tabindex="-1">{{t('模型 Key 的请求与响应')}}</h4>
  <p>{{t('access_key=true 自动生成时，仅本次响应的 model_access_keys[].api_key 返回完整 Key；请立即保存。字符串表示设置调用方已有的自定义 Key，成功响应只返回模型与 Key 元数据，不回显 api_key。null 表示撤销，返回 key:null。省略 access_key 的注册请求保留已有 Key，不返回原 Key。')}}</p>
  <p>{{t('推理应用登记的模型可由 VOS 管理员在「模型与上游 → 模型访问 Key」生成、设置或撤销专用 Key。该 Key 归签发管理员管理，仍只授权所选私有模型。公共模型可直接调用。')}}</p>
  <p>{{t('用 GET、POST 和 DELETE /api/v1/models/access-key 列出、新增或撤销指定模型的 Key。旧版 PUT 只管理旧 Key。模型所有者或管理员使用 VOS token 管理，个人 Key 继续通过 /api/v1/api-keys 管理。列表只返回元数据。')}}</p>
  <p>{{t('普通心跳和重启后的完整快照恢复不会覆盖已保存的放行设置，也不会重新生成或撤销模型 Key。需要修改设置或轮换 Key 时，明确调用配置 API；恢复响应不返回原 Key。')}}</p>
  <pre>{{modelKeyResponses}}</pre>
  <h4>{{t('注册模型时同时设置 Key')}}</h4>
  <p>{{t('access_key=true 自动生成，字符串设置自己的 Key（16 至 512 个可打印 ASCII 字符），null 撤销。model_access_keys 可按原生模型 ID 逐项覆盖；省略时保留已有设置。上游 api_key 只用于请求上游，与 V-Scheduler 的访问 Key 分开。')}}</p>
  <pre>{{registrationKeys}}</pre>
  <h3 id="integration-deepseek" tabindex="-1">{{t('DeepSeek Flash 调用')}}</h3>
  <p>{{t('在模型与上游打开 DeepSeek Flash 的模型设置，选择公开、私有或继承上游。仅所有者和管理员可改可见范围。私有模型仅对所有者和管理员可见可调用。')}}</p>
  <pre>PATCH /api/v1/models
{"upstream_id":"deepseek","model":"api.deepseek.com/deepseek-flash","visibility":"private"}</pre>
  <pre>{{deepseekSetup}}</pre>
  <h4>{{t('私有模型 · VOS 用户')}}</h4>
  <p>{{t('用已登录用户的 VOS access token 设置 VOS_TOKEN。应用内通过 VOS 登录或 fastpath 获取当前用户 token。外部客户端使用 VOS 登录或 OAuth 签发的 access token。')}}</p>
  <pre>{{deepseekPrivate}}</pre>
  <h4>{{t('公开模型 · 直接调用')}}</h4>
  <p>{{t('公开模型可以不带 Key、带有效 Key 或带任意 Key 调用；无效 Key 不授予私有权限。上游 DeepSeek 密钥只由网关用于请求上游。')}}</p>
  <pre>{{deepseekPublic}}</pre>
  <h4>Anthropic Messages / Auto</h4>
  <p>{{t('已校准的 Ollama 对话模型可以用 max_completion_tokens 或 max_tokens 指定输出上限。两者共用同一预算，同时设置或超出预算时返回 HTTP 422。')}}</p>
  <p>{{t('内置 Ollama 在模型目录中按后端声明公布思考能力，仅支持开关的模型只提供开启和关闭。Responses 无状态推理走原生接口，使用 reasoning.effort，Chat Completions 使用 reasoning_effort。vLLM 和在线 API 按各模型声明的参数与档位接入。')}}</p>
  <p>{{t('使用网关 Key 设置 GATEWAY_KEY。局域网调用时，GATEWAY 填上表的网关宿主机地址。同一个聊天模型 ID（包括 Auto）可以通过 Chat Completions 或 Anthropic Messages 调用。网关按上游协议转换请求、普通响应和流式输出。')}}</p>
  <p>{{t('Auto 的 Messages 请求使用可转换的字段。thinking、提示缓存和服务端工具请使用支持这些能力的原生模型。指定模型示例中的 ID 以本机模型目录为准。')}}</p>
  <pre>{{anthropicExamples}}</pre>
  <h3 id="integration-auto" tabindex="-1">{{t('Auto 自动选型')}}</h3>
  <p>{{t('每种推理能力有独立的 Auto 候选。客户端在对应 API 传 model=auto，由网关使用该能力的配置。')}}</p>
  <p>{{t('此能力留空时使用所有可用且支持该接口的模型。勾选后只在所选模型中路由，无可用候选时返回 503。')}}</p>
  <p>{{t('自动候选排序相同时，优先使用已核验权重占用较小的模型；手工候选设置不变。')}}</p>
  <p>{{t('管理员在 Auto 页面勾选候选模型，或用 GET/PUT /api/v1/auto-routing 设置同一份配置。候选绑定 model 和 upstream_id；PUT 完整替换，revision 从最新 GET 读取，冲突返回 409。')}}</p>
  <pre>POST /v1/chat/completions
{"model":"auto","messages":[{"role":"user","content":"Hello"}]}</pre>
  <p>{{t('测试选型不运行回答模型；启用 Jev 时可能产生分类费用。实际调用会运行选中模型。')}}</p>
  <p>{{t('Auto 路由方式可选 rules、request_type、context_size、llm、systemone/jev。前三种无需分类模型；请求类型用 X-VScheduler-Auto-Task 与 request_type_tiers，长度策略用 context_simple_max_tokens/context_standard_max_tokens。聊天分类 llm 从现有 Chat Completions 上游选择，沿用 jev_model/jev_upstream_id，云端须单独许可；所有方式共用候选白名单与资源准入。')}}</p>
  <p>{{t('选择已发现的 systemone 决策模型，设置 classifier=systemone（兼容 jev）、jev_model 和 jev_upstream_id。本地 Ollama 模型无需云端许可，经过资源准入，分类后卸载再调用回答模型；Local-Only 允许本地分类。云端 Jev 可通过 TypeSafe 或 OpenRouter /api/v1 接入，须另开 allow_cloud_classifier=true；失败回退规则。')}}</p>
  <pre>{{autoExamples}}</pre>
  <pre>curl -fsS "$GATEWAY/v1/ocr" -H "Authorization: Bearer $VOS_TOKEN" -F "model=auto" -F "image=@scan.png"
GET /api/v1/auto-routing/candidates
PUT /api/v1/auto-routing
{"capability_candidates":{"ocr":[{"model":"paddle/pp-ocr-v5","upstream_id":"paddle"}]}}</pre>
  <p>{{t('X-VScheduler-Auto-Policy 支持 balanced/fast/quality/economy；X-VScheduler-Auto-Local-Only=true 只能收紧策略。响应头 X-VScheduler-Auto-Model 与 X-VScheduler-Auto-Decision-ID 标识实际选型。工具续轮须使用同一 X-VScheduler-Session-ID，失效返回 409，不静默换模型。')}}</p>
  <p><a href="https://github.com/ictrektech/V-Scheduler/blob/main/docs/auto-routing.md" target="_blank" rel="noopener">{{t('Auto 配置与 API 完整指南')}}</a></p>
  <h3 id="integration-providers" tabindex="-1">{{t('模型与上游')}}</h3>
  <p>{{t('一处配置，VOS 内应用按权限共享使用。')}}</p>
  <p>{{t('从首页「去配置上游模型」进入统一工作区，按上游或应用来源分组。来源网址、编辑、放行和路由在来源卡片中，能力、接口和预算在模型设置中；下载和更新位于权重管理。手动添加上游或单个模型为持久配置，不需要心跳。')}}</p>
  <p>{{t('模型与上游首次打开时卡片默认折叠。点击卡片标题展开；刷新列表会保留手动展开的卡片。搜索会临时展开匹配的卡片，清除搜索后恢复原状态。')}}</p>
  <p>{{t('同一种计算后端共用一张卡片。展开 Ollama 可查看主节点和分节点的 QA、Embedding 和 Rerank；展开 V-Lens OCR 可查看应用自带、分节点和托管的 OCR。模型行的执行节点使用节点管理中的配置名称；无法确认时显示未确认。模型 ID 和 API 调用方式沿用原有值。')}}</p>
  <h3>{{t('原生 Provider')}}</h3>
  <p>{{t('供应商目录来自 Models.dev，原生调用继续使用 pi-ai，其他兼容供应商复用现有代理；目录可离线使用，不代表账号已授权。')}}</p>
  <p>{{t('protocol=pi 复用 pi-ai 1.1.0 处理厂商协议与鉴权；provider 选择原生供应商，provider_credentials 为仅写入的私有凭据，可填写区域、项目及已授权 OAuth 凭据。原生模式对外仍提供 Chat Completions、Responses 和 Messages，不增加容器或端口。旧透明代理、Ollama、Jev 和业务适配保留；目录外模型与供应商扩展仍可使用原有协议。')}}</p>
  <pre>{"name":"DeepSeek Native","kind":"cloud","base_url":"https://api.deepseek.com","protocol":"pi","provider":"deepseek","api_key":"&lt;provider-key&gt;","visibility":"private"}</pre>
  <h3>{{t('Provider 与模型能力')}}</h3>
  <p>{{t('在「模型与上游 → 添加单个模型」可直接填写模型类型、能力与接口。手动添加和注册模型均可通过「模型设置 → 编辑元数据」修改，API 分别使用 POST /api/v1/upstreams 和 PATCH /api/v1/models。注册模型的覆盖在重新注册后保留，可点击「重新识别上游能力」恢复最近声明。上游直接放行时，可从模型行的「放行与路由」取消勾选并保存。')}}</p>
  <p>{{t('上游页面可选厂商预设或自定义中转地址，测试后勾选要导入的模型。模型能力和接口使用复选框；普通聊天上游缺失声明时默认 chat / completion 与 chat_completions，Anthropic 默认 messages。显式接口优先，图片、语音、向量和决策模型不会自动声明为聊天；tools 和 vision 必须按真实能力勾选。')}}</p>
  <p>{{t('Ollama 模型通过 /api/show 自动读取 completion、vision、tools、thinking、embedding、decision 等实际能力，内置实例与手动添加的实例使用同一逻辑。旧版 OpenAI 兼容配置通过 /api/version 识别；读取失败保留已有信息。手动修改后刷新不会覆盖，点击「重新识别上游能力」可恢复自动识别。')}}</p>
  <h3>{{t('Jev 原生决策与中转')}}</h3>
  <p>{{t('TypeSafe / Jev 使用 typesafe 协议和 https://api.typesafe.ai/v1，也可使用实现同协议的自有中转。模型列表读取 models[].name；能力为 decision，接口为 systemone，不会冒充 Harness 聊天模型。工作台选择 System One 后输入包含 state、questions 的 JSON 测试。')}}</p>
  <p><code>POST http://v-scheduler:8080/v1/systemone</code> · <code>http://{{locationHost}}:22888/v1/systemone</code></p>
  <p>{{t('局域网端口以安装配置为准。同域入口为 /api/com.ictrek.v-scheduler/v1/systemone；鉴权沿用本人 VOS token 或网关 Key，受限应用凭据保留原白名单。供应商密钥保存在网关，请求仅重写模型 ID，保留 state、questions、assets、功能头及原生 answers、概率、置信度和 usage；不支持 SSE。')}}</p>
  <h3 id="integration-anthropic-auth" tabindex="-1">{{t('Anthropic 上游鉴权')}}</h3>
  <p>{{t('在模型与上游添加或编辑上游，选择 Anthropic 原生并填写上游 API Key。上游鉴权方式默认自动探测，测试后保存。仅通过受保护的模型列表确认；列表公开、不可用或与推理接口的要求不同时，请手动选择 Bearer 或 x-api-key。')}}</p>
  <p>{{t('配置 API 使用 auth_mode：auto、bearer、x_api_key。探测结果 detected_auth_mode 可为 null，实际请求头见 effective_auth_mode。客户端调用 /v1/messages 可以用 Bearer 或 x-api-key 传 V-Scheduler 凭据；网关不会把它转发给上游。完整字段和示例见「模型与网关 API」。')}}</p>
  <pre>POST /api/v1/upstreams/probe
{"name":"vLLM","base_url":"https://inference.example.com/v1","protocol":"anthropic","auth_mode":"auto","api_key":"&lt;upstream-key&gt;"}</pre>
  <h3 id="integration-register" tabindex="-1">{{t('模型注册 API 与自动能力识别')}}</h3>
  <p>{{t('POST /api/v1/registrations 支持 ollama、typesafe 及现有协议。Ollama 可省略 models 自动发现，也可用 model 或 models 指定子集；两种方式均读取 /api/show，自动识别 vision、tools、thinking、embedding、rerank、decision。能力与接口覆盖顺序为自动识别、顶层 capabilities/endpoints、models 内逐模型声明、model_capabilities/model_endpoints 映射；后者优先，声明能力而未声明接口时重新推断接口，避免专用模型误带聊天接口。普通聊天无声明默认 Chat Completions；Jev 为 decision/systemone。心跳维护服务在线状态，失联后自动移除，完整注册快照心跳支持自动恢复；模型或能力变更时使用相同 service_id 重新注册。')}}</p>
  <p>{{t('能力和接口数组省略或为空时保留自动识别或默认值；注册只声明模型，不自动授予资源预算、执行器审批或强制放行权限。')}}</p>
  <pre>{"service_id":"my-ollama","protocol":"ollama","base_url":"http://my-ollama:11434/v1","models":[{"id":"qwen3.5:2b"},{"id":"bge-m3:latest"}],"heartbeat_timeout_seconds":90}</pre>
  <p><code>POST http://v-scheduler:8080/api/v1/registrations</code> · <code>POST /api/com.ictrek.v-scheduler/api/v1/registrations</code></p>
  <h3>{{t('服务心跳与自动移除')}}</h3>
  <p>{{t('手动上游与单模型是持久配置，不会过期。主动发现服务不可用时自动移除；程序注册服务按 heartbeat_after_seconds 发送心跳，heartbeat_timeout_seconds 默认 90 秒，兼容 ttl_seconds。healthy=false 立即下线；携带完整注册快照的心跳可在短暂掉线或网关重启后自动恢复。目录下线不释放运行中的资源，仍需停止确认。')}}</p>
  <p><code>POST /api/v1/registrations/{id}/heartbeat</code></p>
  <pre>{"service_id":"my-worker","base_url":"http://my-worker:8000/v1","protocol":"chat_completions","model":"my-model","heartbeat_timeout_seconds":90,"healthy":true}</pre>
  <h3>{{t('应用和模型自动发现')}}</h3>
  <p>{{t('安装支持的应用后，网关会按发现间隔读取其可用模型与服务。内置三个 Ollama 由本应用直接接入；其他应用支持 Image Studio、V-Voice、V-Music、ML Server 和视频结构化服务。')}}</p>
  <p>{{t('V-Voice 就绪后会主动接入调度器，自动绑定已校准的执行器与模型映射。外部云端服务可在上游页面配置。')}}</p>
  <p>{{t('自动绑定必须收到 configured=true 且 binding_revision 与当前下发版本一致的回执；HTTP 200 或绑定文件存在不代表已接入。应用升级或重启后自动重试，原身份和资源校准继续核验。')}}</p>
  <p>{{t('参考图许可由 Scheduler 自动绑定下发：匹配标定中 reference_allowed=true 的模型进入排序后的 reference_models；省略或 false 默认不授权，非布尔值产生 invalid reference approval。异步绑定始终携带该数组，同步绑定不携带。该服务间字段不改变任务、许可或远端登记 API，接收应用须支持它才可使用参考图。可在「节点管理 → 应用统一接入」检查接入与预算，并在「API 文档 → 应用接入」查看契约。')}}</p>
  <p>{{t('V-Voice 0.0.27 保留 ONNX、声纹与 audio.cpp GGUF，移除四个 PyTorch 原生音乐模型；绑定以实际就绪模型和匹配审批为准。')}}</p>
  <h3 id="integration-scheduling" tabindex="-1">{{t('注册调度模式与直接放行')}}</h3>
  <p>{{t('注册只让模型可被发现，不代表资源预算和执行器已获批。自管的外部推理服务可由管理员在注册时声明 scheduler.mode=direct；需要资源调度的服务应完成节点、执行器、模型预算审批与绑定。不要用直接放行掩盖缺失的资源绑定。')}}</p>
  <p>{{t('scheduler 策略需要管理员 VOS 身份。direct 跳过资源许可；cloud 声明远程云端计算；permit 需要 executor_id 和 completion=synchronous；delegated 由应用承担任务完成与停止回执。省略 scheduler 时按受管服务处理，不会自动获得预算。')}}</p>
  <p>{{t('注册时的 scheduler.mode=direct 与上游界面的直接放行是同一设置：服务器统一保存为 routing.direct。两者都跳过资源许可、模型预算、路由并发与熔断检查；暂停、模型权限和协议能力检查仍生效。API 设置后界面显示相同状态，界面关闭后 API 也读取到 false，正常心跳不会重新开启。模型级修改使用内部 upstream_id/native_model_id；公开调用仍使用模型目录返回的完整 id。')}}</p>
  <pre>GATEWAY=http://v-scheduler:8080
# Administrator VOS token; not a personal/model inference key.
# Save the full snapshot as registration.json for recovery heartbeats.
curl -fsS "$GATEWAY/api/v1/registrations" -H "Authorization: Bearer $VOS_TOKEN" -H 'Content-Type: application/json' -d '{"service_id":"my-infer","base_url":"http://my-infer:8000/v1","protocol":"chat_completions","visibility":"private","models":[{"id":"chat-a","capabilities":["chat","completion"],"endpoints":["chat_completions"]}],"scheduler": {"mode": "direct"},"heartbeat_timeout_seconds":90}'
# For metadata/policy changes, POST the same service_id again.
# Heartbeats renew health; a full snapshot restores a missing registration.
curl -fsS "$GATEWAY/api/v1/registrations/registered-my-infer/heartbeat" -H "Authorization: Bearer $VOS_TOKEN" -H 'Content-Type: application/json' --data-binary @registration.json
# Upstream-wide direct routing: send ALL routing fields (full replacement).
curl -fsS -X PUT "$GATEWAY/api/v1/upstreams/registered-my-infer/routing" -H "Authorization: Bearer $VOS_TOKEN" -H 'Content-Type: application/json' -d '{"weight":1,"max_inflight":0,"disabled":false,"direct":true}'
# Per-model override. false removes it; upstream direct still applies.
curl -fsS -X PUT "$GATEWAY/api/v1/model-routing" -H "Authorization: Bearer $VOS_TOKEN" -H 'Content-Type: application/json' -d '{"model_id":"registered-my-infer/chat-a","direct":true}'
</pre>
  <p>{{t('在「模型与上游」展开目标节点的「模型设置」。VOS 管理员可管理「模型访问 Key」、修改「适用领域」，并从受支持能力中勾选要对外显示的能力。V-Voice 和 Image Studio 依据完整部署模型 ID 独立保存设置。旧模型 ID 仍可使用。')}}</p>
  <p>{{t('外部调用使用网关地址、完整部署模型 ID 和对应的 V-Scheduler Key。V-Voice 调用 POST /v1/audio/transcriptions。Image Studio 使用目录列出的图像或视频端点，提交后用同一把 Key 通过 /v1/images/jobs 查询或下载。打开「API 文档」查看请求、状态和错误。')}}</p>
  <p>{{t('VOS 管理员可在「模型与上游 → V-Voice → 分节点模型设置」选择「直接放行」或「取消放行」。通过 PUT /api/v1/model-routing 操作时，分节点的 model_id 使用目录中的完整 v-voice/<model>@deployment-<id>。开关仅影响该部署尚未分配的转写任务。放行后仍校验节点状态、执行器预算和硬资源上限。')}}</p>
  <h3 id="integration-reference" tabindex="-1">{{t('完整 API 索引与错误处理')}}</h3>
  <p>{{t('在对应 API 页签查看模型与网关、调度管理、模型管理和镜像仓库接口。下面的完整参考按服务列出接口索引，包含 Key、可见范围、能力、Auto、节点心跳、资源查询、下载选文件和模型停止。')}}</p>
  <p>{{t('推理部署在运行时启动或断线时保留全部页签，内容区显示原因并自动重试。也可点「重试连接」，无需刷新整个页面。调度管理 API 中的运行时健康检查沿用原有接口。')}}</p>
  <p>{{t('401/403 检查 VOS 身份、所有者与管理员权限；推理 Key 不能修改配置。503 SCHEDULER_BINDING_MISSING/INVALID 表示缺失或无效的资源绑定，MODEL_RESOURCE_POLICY_NOT_APPROVED 表示模型预算尚未批准；查看高级控制中的接入状态与日志。429 按 Retry-After 重试或设置队列等待；不要自动重放已经开始的计算。上游 400 上下文超限应缩短输入或修改上游配置，不是资源预算不足。')}}</p>
  <p><a href="https://github.com/ictrektech/V-Scheduler/blob/main/docs/api-reference.md" target="_blank" rel="noopener">{{t('按服务查看完整 API 参考')}}</a></p>
  <h3 id="integration-nodes" tabindex="-1">{{t('节点注册与资源查询')}}</h3>
  <p>{{t('启动分节点 Ollama 模型后，主节点会自动按目标节点容量和权重大小登记资源预算。模型保持加载、权重标识匹配、目标节点调度心跳正常且绑定就绪后，才会出现在可调用目录和 Auto 候选中。停止模型或节点心跳中断后会自动撤出。')}}</p>
  <ol>
   <li>{{t('管理员创建一次性节点邀请。VOS App 的组件用邀请登记节点并安全保存 worker 凭据。管理员批准节点容量后，组件可上报资源、提交执行器申请和查询本节点。')}}</li>
   <li>{{t('执行器申请用 resources 声明单次计算预算，用 upstream_urls 声明网关可达的服务地址。管理员审核后才能执行。模型发现另外使用网关的模型注册接口。')}}</li>
   <li>{{t('节点心跳上报实际采样。查询响应区分批准容量、驻留、预约、剩余预算和实时遥测；剩余预算未扣安全保留，也不保证本次能取得许可。遥测过期时 report 为 null。')}}</li>
   <li>{{t('在「节点管理 → 节点与权限 → VOS 应用发现的节点」可查看与「资源与任务 → 执行资源」一致的宿主机实测数据，包括 CPU 使用率与逻辑处理器数、内存已用／总量／可用、GPU 使用率及采样时间。采样缺失或过期时会显示暂不可用。节点发现记录可以仍然有效。两处沿用调度管理 API 的 GET /nodes，内置推理采样位于 modelinfer_source.node.host_resources。')}}</li>
  </ol>
  <pre>{{nodeCommands}}</pre>
  <h4>registration.json</h4>
  <pre>{"protocol_version":1,"node_id":"compute-a","display_name":"Compute A","instance_id":"instance-a","boot_id":"boot-a","session_id":"session-a","worker_token":"&lt;locally-generated-worker-token&gt;"}</pre>
  <p>{{t('管理员用 POST /nodes/{id}/approve 批准节点，用 POST /executors/{id} 启用执行器。版本和审批字段见调度管理 API。')}}</p>
  <h4>executors.json</h4>
  <pre>{{executorExample}}</pre>
  <h4>heartbeat.json</h4>
  <pre>{"session_id":"session-a","report":{"observed_at":"&lt;UTC ISO timestamp&gt;","cpu_logical_count":8,"cpu_used_percent":20,"memory_total_mib":16384,"memory_available_mib":8192,"gpus":[]}}</pre>
  <p>{{t('示例数值仅说明格式。生产节点由 VOS App 自动上报真实采样，无需手工安装 Agent。ModelInfer 的观察节点仍由所属应用管理。')}}</p>
  <h3 id="integration-application-backends" tabindex="-1">{{t('为接入应用指定执行节点')}}</h3>
  <p>{{t("应用负责自己的部署、模型管理和推理界面。浏览器使用 VOS 用户身份调用所属应用；应用后端使用自己的 Scheduler 服务 Bearer。管理员可用 POST /service-identities 为应用发放凭据。Scheduler 提供通用节点发现、部署、权重通道、登记和执行回执。")}}</p>
  <p><code>/api/com.ictrek.v-scheduler/scheduler/api/v1</code> · <code>http://v-scheduler:8080/scheduler/api/v1</code></p>
  <ol>
   <li>{{t("发现节点和镜像。用 GET /managed-nodes 读取节点名称和 Profile，用 GET /backend-deployment-access/{app_id} 确认本应用可用的 targets 和 images。应用在安装后的 Compose 中用 x-v-scheduler-backend-images 声明各 Profile 的完整发布镜像。部署使用目标 Profile；DGX Spark 使用经验证的 ARM64 CUDA 镜像。")}}</li>
   <li>{{t("部署后端。用 POST /backend-deployments 提交目标、匹配的镜像和端口。重复同一创建请求时保留 request_key 和参数。查询 GET /backend-deployments/{id}，等 running 且 endpoint 可用再准备模型。pending 包括镜像拉取、按目标架构中转和容器启动。")}}</li>
   <li>{{t("私有仓库镜像。VOS 管理员在镜像仓库 → 设置 → 上游认证保存仓库主机名和拉取凭据。新部署和重试自动使用。SSH 节点优先按目标架构直拉，失败时主节点用同一份凭据获取带标签镜像并传给目标。应用提交已发布的镜像引用，部署请求字段和认证方式保持一致。")}}</li>
   <li>{{t("准备并登记模型。优先校验节点上可用的只读 Model Hub 文件；共享不可用时按回执偏移分块复制。Worker 用 Scheduler 注入的通道凭据处理受保护的请求。核对大小和 SHA-256 并取得 verified: true 后，向 POST /backend-deployments/{id}/models 提交 model_id 和 transfer_id。符合目标和预算要求时可直接登记，匹配的实测校准可覆盖预算。")}}</li>
   <li>{{t("调用指定节点。应用读取 GET /backend-deployments/{id}/models，保留 deployment_id、model_id、node_id、executor_id、profile 和 task_type，并显示模型与节点的选择项。用 POST /tasks 指定执行器，资源不足时在所选节点排队。用 GET /tasks/{id} 核对实际 node_id 和 executor_id，结合应用回执检查 deployment_id。位置失效或回执不符时提示重新选择。未结束的任务可用 POST /tasks/{id}/cancel 请求取消。")}}</li>
   <li>{{t("检查 Agent 和镜像。BACKEND_EXECUTOR_TARGET_NOT_READY 时检查已批准的目标绑定和新鲜心跳。用 GET /nodes 核对 application_backend_dispatch，并使用与控制器同版的 Agent 验证接入。收到 BACKEND_IMAGE_PULL_FAILED 时检查仓库认证、连通性、目标架构和镜像引用。")}}</li>
  </ol>
  <details>
   <summary>{{t("应用自有后端的部署、登记与调用示例")}}</summary>
   <p><code>Authorization: Bearer &lt;app-service-token&gt;</code> · <code>Content-Type: application/json</code></p>
   <h4><code>POST /backend-deployments</code></h4>
   <pre>{{backendDeployment}}</pre>
   <h4><code>POST /backend-deployments/{id}/models</code></h4>
   <pre>{{backendRegistration}}</pre>
   <p>{{t("登记时可选 budget，按字段指定 CPU 毫核、内存 MiB 或 GPU 显存 MiB。省略字段继承默认值，实测校准保留为下限。响应 data.resources 返回生效预算。")}}</p>
   <h4><code>POST /tasks</code> · <code>Idempotency-Key: example-request-1</code></h4>
   <pre>{{backendTask}}</pre>
  </details>
  <p>{{t('用 GET /backend-deployments/{id}/model-hub 核对 configured_transport 和实际挂载。主节点 NFS 复用已校验版本，自管节点用 /model-hub/downloads 在目标下载。只在节点选择复制时续传权重。切换设置后，旧模型暂停新任务，后端空闲后重新挂载和登记。')}}</p>
  <p>{{t('权重方式为 local 时，支持该接口的 worker 可用 GET /backend-deployments/{id}/model-hub/models/{model_id}/manifest 生成共享清单。提交清单、校验并登记后即可使用目标节点权重。')}}</p>
  <p>{{t('应用以自己的服务令牌删除其 SSH 后端，管理员也可调用。默认保留副本。can_delete_weights 为 true 时，可在删除时清理该部署的 /data/weight-transfers。轮询部署详情，removed 表示完成。cleanup_failed 时沿用同一选项重试。')}}</p>
  <pre>DELETE /backend-deployments/{id}?delete_weights=true</pre>
  <p><a href="https://github.com/ictrektech/V-Scheduler/blob/main/docs/application-backend-deployment.md" target="_blank" rel="noopener">{{t("通用后端接入与完整字段")}}</a></p>
  <h3 id="integration-remote-ollama" tabindex="-1">{{t('分节点后端')}}</h3>
  <p>{{t('在节点管理中一次部署节点后端和 Ollama 两个容器。Ollama 容器内运行对话、向量、重排三个进程，按需加载模型。controller 和 PGV 留在主节点。')}}</p>
  <p>{{t('管理 API 使用 VOS 管理员 Bearer 令牌。调用 PUT /ollama-nodes/{id}?mode=managed 即可部署并接入独立后端，提交后轮询 GET。mode=existing 是兼容旧版接入的 API 参数。')}}</p>
  <p>{{t('部署中查询 GET /ollama-nodes 或 GET /ollama-nodes/{id} 获取 deployment_progress。镜像准备分别报告阶段、就绪数量和已知字节数。模型准备、SSH 传输和下载进度由各自任务回执提供。')}}</p>
  <p>{{t('通过 runtime/{role}/{action} 启停模型，通过 models 管理权重。模型与上游显示节点模型 ID、调用地址和访问 Key 设置。')}}</p>
  <p>{{t('完整字段、状态与响应见调度管理 API 的分节点后端分组。撤销默认保留权重。')}}</p>
  <p>{{t('Model Hub 继续支持 v-scheduler:6005、旧别名、原宿主端口和 VOS 路径。新应用可使用 v-scheduler-node-backend:6005。已有应用无需迁移调用地址、请求或认证。')}}</p>
  <p>{{t('版本 API 的 images 按实际容器返回。读取 Ollama 角色请使用 images[].components。')}}</p>
  <p>{{t('使用 POST /ollama-nodes/{id}/transfers 统一准备权重，method 为 download、nfs 或 ssh，source 为 hf、ms 或 ollama。失败后调用 POST /ollama-nodes/{id}/transfers/{job_id}/retry 续传原任务。查询节点的 nfs_available 判断共享是否可用。')}}</p>
  <p>{{t('应用调用主网关。对话用 /v1/chat/completions，向量用 /v1/embeddings，重排用 /v1/rerank。用 PUT /api/v1/models/access-key 配置模型 Key。请求用 VOS 管理员用户令牌，生成的明文 Key 只返回一次。')}}</p>
  <pre><code>PUT /ollama-nodes/{id}?mode=managed
POST /ollama-nodes/{id}/downloads
{"source":"ollama","model_id":"smollm2:135m"}
POST /ollama-nodes/{id}/runtime/qa/start
{"model":"smollm2:135m","keep_alive":"-1m"}
PUT /api/v1/models/access-key
{"upstream_id":"ollama-node-NODE_ID-qa","model":"ollama-node-NODE_ID-qa/smollm2:135m","access_key":true}
POST /v1/chat/completions
{"model":"ollama-node-NODE_ID-qa/smollm2:135m","messages":[{"role":"user","content":"Hello"}]}</code></pre>
  <h3 id="integration-lifecycle" tabindex="-1">{{t('节点、应用、预算与停止的统一流程')}}</h3>
  <p>{{t('节点遥测由 VOS App 内置组件自动上报；应用登记已批准的执行器并定时心跳，停止请求经原生退出及权重卸载核验后释放预约。')}}</p>
  <p>{{t('节点约每 2 秒上报，超过 12 秒无心跳暂停新准入。应用按响应间隔心跳（当前 5 秒），超过 20 秒暂停该执行器新准入；心跳恢复后重新核验。用户无需 SSH 或手工部署 Agent。')}}</p>
  <p><code>GET /scheduler/api/v1/integrations</code> · <code>POST /scheduler/api/v1/integrations</code> · <code>POST /scheduler/api/v1/integrations/heartbeat</code></p>
  <pre>{"protocol_version":1,"revision":0,"executors":["approved-executor-id"],"stop_protocol":"permit-native-exit-v1"}</pre>
  <p>{{t('注册仅引用已批准的执行器，不接受自报预算或任意控制地址。应用使用私有服务身份保存 revision；同内容重注册保留版本，409 时先读取最新状态。模型路由注册与服务卡片仍按同一实例关联。')}}</p>
  <p><code>POST /scheduler/api/v1/permits/{id}/stop</code> → <code>POST /scheduler/api/v1/integrations/heartbeat</code> → <code>POST /scheduler/api/v1/permits/{id}/stopped</code></p>
  <p>{{t('停止命令包含许可、执行器、模型、execution_id 和 nonce。应用先取消实际执行并卸载权重，再携带原执行凭据回报 native_exit_barrier、model_unloaded 与 evidence；错误或缺失回执不释放资源。异步任务继续使用 tasks/{id}/cancel 与原执行报告。')}}</p>
  <p>{{t('节点管理中的「应用统一接入」可查看应用心跳、节点与批准预算，并请求停止已接入的执行。旧应用继续使用已验证的原自动绑定；不支持此停止协议的应用不会显示为已完成接管。')}}</p>
  <p>{{t('重启后，失效的 V-Voice 绑定会等待当前节点资源重新校验，调度服务可继续启动。打开「节点管理 → 应用统一接入」检查节点和批准预算，确认语音模型就绪后重试转写。许可和转写 API 契约保持不变。')}}</p>
  <p>{{t('V-Voice（含配乐）、V-Sub、Desensitize 和 Image Studio 在可信绑定后自动登记。调用方 V-ChatCut、HybRAG 复用实际执行端，不重复申报预算。')}}</p>
  <p>{{t('应用私有目录保存已确认停止的回执，重启后继续重试；未知执行不推定停止。阻塞式原生调用须等待实际返回及卸载，异步任务在统一接入页面使用取消。')}}</p>
  <p>{{t('GPU 槽位是调度并发计数，不是独立显存。统一内存预算只计一份：Thor 的 SenseVoice、Kokoro 和 CAM++ 使用实测的 4 GiB 共享内存预算；较大语音与音乐模型使用各自校准。192 的 CPU 语音记录为 1.75 GiB、GPU 并发计数 0，不因统一内存就自动改为 GPU 执行。')}}</p>
  <h3 id="integration-controls" tabindex="-1">{{t('计算启动与停止 API')}}</h3>
  <p>{{t('应用注册已批准算力时，可选 controls：executor_id、start_url 和 stop_url；仅停止可省略 start_url。地址必须与执行器已批准服务同 origin。POST /scheduler/api/v1/integrations/executions 先准入再启动，停止沿用 permits/{id}/stop 与原生证明；启动超时保留预约，不重放计算。')}}</p>
  <pre>{"controls":[{"executor_id":"my-compute","start_url":"http://my-app:9000/compute/start","stop_url":"http://my-app:9000/compute/stop-and-unload"}]}</pre>
  <p><a href="https://github.com/ictrektech/V-Scheduler/blob/main/docs/application-compute-controls.md" target="_blank" rel="noopener">{{t('计算控制 API 完整指南')}}</a></p>
  <h3 id="integration-queue" tabindex="-1">{{t('推理等待队列')}}</h3>
  <p>{{t('本地推理设置 X-VScheduler-Queue-Wait-Seconds（1..300）、X-VScheduler-Priority（background/interactive/high）和唯一 X-VScheduler-Request-ID。开启内置驻留且身份已验证时，未设置等待默认等 30 秒；显式 0 保持立即准入。试聊默认等待 120 秒，可查看位置并取消。')}}</p>
  <p><code>GET /api/v1/inference-queue</code> · <code>DELETE /api/v1/inference-queue/{id}</code></p>
  <p>{{t('队列按用户和应用隔离；每等待 30 秒提升一级优先级，默认不抢占运行中的计算；协作抢占须双方显式同意。等待不预约资源，重启不重放请求；总超时应覆盖排队、冷加载和推理。')}}</p>
  <h3>{{t('优先级与协作抢占')}}</h3>
  <p>{{t('只有接收端心跳正常且支持原生停止证明的执行器才执行抢占；其他执行继续排队等待，不强杀，不跳过停止证明。')}}</p>
  <pre>{"scheduling":{"priority":"high","preemptible":false,"allow_preemption":true,"force_admission":false}}</pre>
  <p>{{t('tasks 和 permits 接受 scheduling；默认不抢占。priority 为 background、interactive 或 high，等待每 30 秒提升一级。高优先级排队先执行；只有双方显式同意才请求低优先级运行任务让出资源。')}}</p>
  <p><code>X-VScheduler-Priority</code> · <code>X-VScheduler-Preemptible</code> · <code>X-VScheduler-Allow-Preemption</code> · <code>X-VScheduler-Force-Admission</code></p>
  <p>{{t('V-Voice、V-Sub、Desensitize 通过请求头传递这些参数；Image Studio 的生成 JSON 接受 scheduling。旧执行和权重未确认退出时继续占用预算，不能因抢占请求或超时强行释放。')}}</p>
  <p>{{t('Image Studio 的可重启任务在确认停止后回队列，使用新 attempt/fence 从头重跑，受已批准尝试次数限制。没有断点能力时不称为暂停；同步调用不会自动重放，用户取消优先于抢占重排。')}}</p>
  <p>{{t('force_admission 需要控制器再次核验管理员身份并审计；普通应用不能自行启用。通过 X-VScheduler-Admin-Authorization 临时交接当前管理员 token，不写入任务或重启回放。强制尝试仍保留实测预算、硬件容量、节点新鲜度、停止证明及至少 1 GiB 主机内存。')}}</p>
  <p>{{t('统一内存节点可由管理员明确配置 safety_reserve.memory_mib 为 1024；未配置节点保留自动余量。准入仍须满足本次实测预算、已有预约及安全保留，不能仅因剩余 1 GiB 就运行任意模型。')}}</p>
  <p>{{t('优先级属于本次请求或任务，不属于模型。已放行请求不受普通队列阻塞；其他请求按任务优先级和等待时间排序。同一后端实例的权重只保留一份，运行预算不足时排队。')}}</p>
  <h3>{{t('原生应用统一等待准入')}}</h3>
  <p>{{t('原生执行端通过 POST /scheduler/api/v1/permits/wait 申请准入，JSON 为 {"request":原 permits 请求,"wait_seconds":30}；默认等待 30 秒，X-VScheduler-Queue-Wait-Seconds 可设为 0..300，0 表示立即尝试。等待只保存身份与顺序，不预约模型权重，不启动或重放推理；超时返回 429 QUEUE_TIMEOUT。V-Voice、Desensitize、V-Sub 在本地执行锁之前进入统一队列，同一已批准原生进程只保留一条执行通道；不同进程的实际副本分别预算。授权强制请求先行，其后按本次任务优先级、等待老化和到达顺序执行。其他应用申请资源不会无条件卸载空闲 Ollama，只有内存不足才请求卸载，确认停止后才释放预算。')}}</p>
  <h3 id="integration-residency" tabindex="-1">{{t('模型驻留与卸载')}}</h3>
  <p>{{t('在模型仓库的「模型接入状态」设置空闲保留秒数，默认 60，范围 0..600；0 表示每次卸载。QA、Embedding、Rerank 可同时驻留，空闲时保留已确认内存；调用前恢复完整计算预算，资源不足才按空闲先后卸载。')}}</p>
  <p><code>GET /api/v1/model-residency</code> · <code>PUT /api/v1/model-residency</code> · <code>{"idle_seconds":60}</code></p>
  <h3>{{t('模型接入状态')}}</h3>
  <p>{{t('VOS 管理员在「权重管理 → 模型接入状态」可查看权重进度、服务状态和执行位置。内置 Ollama 显示本机 VOS，外部服务显示网关连接的上游主机。若上游使用代理，其后的物理节点无法确认。远程权重标为由上游管理。在「模型与上游」选择模型并点「测试」，发送试聊请求后返回状态页查看实际选中的上游、结果和时间。失败可在试聊中查看可达性、网络、鉴权、模型未加载或超时等原因。同一登录身份在当前浏览器刷新后仍能看到每个模型与上游的最近结果。浏览器清除站点数据或禁用本地存储时，刷新后可能无法恢复。')}}</p>
  <p>{{t('GET /api/v1/model-lifecycle 需要 VOS 管理员。download 为 null 或包含 phase 和 0–1 的 progress；model_running 为布尔值或 null；upstream_models 中 weight_source 为 upstream 或 unlinked。POST /api/v1/upstreams/probe 返回可选的 diagnosis 和 test_diagnosis，包含 code 和 reachability（reachable、unreachable、unknown）。试聊通过正常 /v1 接口调用。 界面使用既有 GET /api/v1/upstreams 的 id、source 和 base_url，仅从地址显示主机与端口；使用 GET /api/v1/auth/me 的 auth_method 和 identity.sub 隔离当前浏览器中的试聊结果。最多保留 200 个模型与上游的最近状态、时间和主机，试聊内容不写入存储。API 契约无变化。')}}</p>
  <p>{{t('通过推理服务的 metadata.model_bindings 将后端模型名称关联到仓库模型 ID。状态页统一显示权重、网关路由、后端健康与调度绑定，并说明不可调用原因；配置就绪不代表当前资源一定可用。')}}</p>
  <p><code>GET /api/v1/model-lifecycle</code> · <code>{"metadata":{"model_bindings":{"served-name":"hf://org/repo"}}}</code></p>
  <p>{{t('这些接口属于网关：容器内使用 http://v-scheduler:8080，宿主机使用上表的网关映射端口。驻留设置和完整接入状态需要管理员身份。')}}</p>
  <h3 id="integration-diagnostics" tabindex="-1">{{t('诊断日志')}}</h3>
  <p>{{t('认证过期和请求重试在后台自动恢复，主界面保留已加载内容；技术事件在「高级管理 → 诊断日志」查看。应用使用 VOS 桥接刷新凭据，日志只保存当前浏览器会话的安全事件码，不保存 token、密钥或原始响应。')}}</p>
  <h3 id="monitor-dependencies">{{t('节点监控依赖自动准备')}}</h3>
  <p>{{t('在「推理部署 → 节点监控」添加节点或点击「部署 / 重新部署」后，系统复用节点管理中保存的连接和权限：先使用节点已有镜像，缺失时自动下载到内置镜像中心，再分发并启动监控。计算节点无需访问外网。「部署进度」显示下载、分发和具体错误；恢复连接后在当前页面重新部署即可。首次下载需要主节点能访问镜像源，已有镜像可离线复用。')}}</p>
  <p>{{t('添加节点后自动部署监控。节点列表和部署选择使用登记名称，扫描得到的主机名单独显示。Docker Hub 不可达时，可在 VOS 应用设置中填写「节点监控 Docker Hub 加速源」，内置监控镜像优先使用该源。')}}</p>
  <p>{{t('监控依赖通过节点管理的镜像传输模块，经已登记的 SSH 或本机通道导入 Docker。目标节点只需 Docker，不要求安装 socat、skopeo 或配置不安全镜像仓库。主节点镜像仓库可保持回环监听，无需绑定宿主机 IP；API 路径、字段和权限不变。')}}</p>
  <p>{{t('监控接口与字段保持兼容：管理员使用现有 VOS Bearer 令牌，POST /inference/runtime/nodes/{id}/monitor/deploy 无请求体，GET /inference/runtime/nodes/{id}/monitor 查询组件和步骤。组件状态为 pending、deploying、deployed、failed；steps 的状态为 running、succeeded、failed。ensure-image 步骤现在包含自动下载进度，last_error 保留具体失败原因。')}}</p>
  <p>{{t('在「推理部署 → 运行详情 → 接入配置」开启本地反代，监听端口选择自动分配或 31000–31100。使用页面显示的宿主机映射端口和模型服务认证。VOS 可设置 101 个连续空闲 TCP 端口来避开占用。GET /inference/runtime/deployments/{id}/access 返回 local_proxy.published_port，PUT /inference/runtime/deployments/{id}/local-proxy 设置 enabled 和 port。')}}</p>
  <p>{{t('内置公共监控镜像在原站下载失败后，自动使用镜像中心目录中的匹配镜像源重试，镜像名称不变。自定义镜像不会自动使用公共镜像源；取消下载后不再换源。')}}</p>
  <p><a href="https://github.com/ictrektech/V-Scheduler/blob/main/docs/node-management.md#monitoring-dependencies" target="_blank" rel="noopener">{{t('节点监控接口与故障恢复')}}</a></p>
  <h3>{{t('开发文档')}}</h3>
  <p><a href="https://github.com/ictrektech/V-Scheduler/blob/main/docs/application-integration.md" target="_blank" rel="noopener">{{t('应用接入指南')}}</a> · <a href="https://github.com/ictrektech/V-Scheduler/blob/main/docs/integration-standard.md" target="_blank" rel="noopener">{{t('公开 API 与接入标准')}}</a> · <a href="https://github.com/ictrektech/V-Scheduler/blob/main/docs/unified-application.md" target="_blank" rel="noopener">{{t('统一应用说明')}}</a></p>
 </article>
</template>
<style scoped>.endpoint-table{overflow:auto}.integration-guide{padding:24px;line-height:1.8}.integration-guide h3{margin-top:24px}.integration-guide table{margin:18px 0}.integration-guide a{color:#265cc2}.integration-guide code{overflow-wrap:anywhere}.guide-contents ul{display:flex;flex-wrap:wrap;gap:6px;list-style:none;padding:0;margin:8px 0}.integration-guide h3[id]{scroll-margin-top:24px}</style>
