# MVP 验证记录

日期：2026-10-13。执行环境为获授权 tc232 隔离测试服务，代码从本地同步，测试数据与产物位于 `~/dev/build/V-Scheduler/`；没有修改已安装 VOS、Cluster Manager 或现有业务容器。

- Rust：节点与应用 DTO、单位转换、公开字段白名单、URL 凭据拒绝，以及 GPU 槽位请求必须具有真实遥测，5 项通过。
- 界面：Vue/TypeScript 生产构建通过；语言回退、订阅优先于快照、旧平台存储只读、手动覆盖及状态保留，4 项通过。
- Image Studio：68 项通过，包括已绑定任务鉴权、路径约束、同名不同扩展文件的原子写隔离、独立 Linux 进程租约超时后的停止与回收。
- V-Router：完整 Go 测试及 race 检查通过；覆盖云端绕过、共享本地许可、准入拒绝、delegated 避免双重预约、流中断保留隔离。
- 版本脚本：6 个模拟协议场景通过，覆盖成功、脏工作区、已有本地/远端标签、远端查询失败、推送失败；使用模拟 Git 命令，不运行真实 Git、不发布任何标签。
- 包模板：manifest/profiles/conflicts、导航和 Agent projects 路径及 workflow YAML 校验通过；主 compose 与两种 Agent compose 均通过目标机器 `docker compose config`。两种镜像 profile 的 dry-run 通过。
- 真实端到端：实际 Image Studio 原业务入口提交两个 sd-turbo CUDA 任务，验证单槽排队、幂等/冲突、服务身份隔离、真实 PNG、停止后释放、controller 重启、排空和排队取消、在线许可与图像任务共享预算、suspect 保留、运行中取消停止确认。
- 故障与恢复：Agent 被终止后，controller 租约到期保留预约并进入 recovering；恢复持久 journal 后只对账原 attempt，无并行重放，最终释放。任务可能在失联期间自行完成；这个场景不声称真实 CUDA 子进程一定由 watchdog 杀死。独立进程超时停止由上面的 Linux supervisor 测试覆盖。
- VOS 适配：使用与已核验源码 DTO 一致的只读契约模拟源，验证新节点仅观察、资源单位、节点/本机安装实例关联、字段脱敏，以及来源不可达时保留旧值并标记过期。
- 浏览器：实际构建页面检查 API 文档和新图标；演示模式中验证取消后转终态、删除确认/输出保留说明、人工重试回队列，切换繁中保持操作后的页面状态。演示操作不代表生产业务操作。

## 首版发布验证

- AMD64（tc232）与 ARM64（tc229）原生镜像构建、容器 CLI / UI 文件检查、仓库推送、飞书写入与回读通过；标签分别为 `amd_20261013` / `arm_20261013`，registry manifest 架构分别为 `amd64` / `arm64`。
- 两套实际发布镜像使用临时网络、专用 PostgreSQL 18 容器与随机身份配置，通过数据库迁移、健康检查、UI 和鉴权任务 API；验证容器与网络已清理。
- [GitHub v0.0.1](https://github.com/ictrektech/V-Scheduler/releases/tag/v0.0.1) 的 `v_scheduler_0.0.1_pull.tar` 已下载核验：外层仅 `app.tar.gz`，内层版本、完整镜像引用、两套 Agent projects、导航及三种语言说明正确，无残留模板变量。SHA-256：`9ed96f9c27ddbade206c16e2b8ce4eb463fb6e67c067fdc318a3d6a65fad9cbe`，与 GitHub asset digest 相同。
- [发布 CI](https://github.com/ictrektech/V-Scheduler/actions/runs/38339762990) 的前端、协议测试、飞书读取、打包和 GitHub 发布步骤通过；首次 App Store 步骤因缺少仓库级 Secrets 失败。补齐后，[续发 CI](https://github.com/ictrektech/V-Scheduler/actions/runs/38341855065) 下载已有 GitHub 安装包并成功发布，商店返回 `com.ictrek.v-scheduler@0.0.1`；没有重建或升版。
- 修复后的分离发布工作流通过 YAML、发布/重试条件和全部 shell 步骤语法检查。

## 商店列表兼容修复（0.0.3）

上传成功不代表 VOS 客户端可解析 manifest。首版缺少 `profiles[].description`，使用 VOS 原生 `vos-app-manifest` 模型复现：`profiles[0]: missing field description`；客户端目录会跳过解析失败的应用。另将未在分类枚举内的 `tools` 修正为 `system`。0.0.2 仅修正分类，完整修复位于 0.0.3。

- 补齐 AMD64 / ARM64 profile 描述；打包检查验证支持的分类和每个 profile 的描述，回归检查能拒绝缺少描述的包。
- 完整修复 manifest 通过 VOS 原生模型反序列化及 `validate()`；实际发布包与公开 metadata 的 manifest 字节一致。
- [0.0.3 发布 CI](https://github.com/ictrektech/V-Scheduler/actions/runs/38348346765) 的 GitHub 和 App Store 作业均成功；商店返回 `com.ictrek.v-scheduler@0.0.3`，渠道 `stable`。沿用原服务镜像，没有改动 VOS 平台代码。
- tc229 的实际 Safari 应用商店页面刷新目录后，搜索 `scheduler` 正常显示「V-Scheduler 资源调度 v0.0.3」，图标及描述可见。
- `v_scheduler_0.0.3_pull.tar` SHA-256：`89b83e2639396de3a7804160dceb5b289723392c0ddceba167f0d790ce1c81d4`。

以上为 0.0.3 阶段的边界；后续目标机器验证见下文。

## tc192、tc229 实际 VOS 验证（0.0.9）

- [0.0.9 发布 CI](https://github.com/ictrektech/V-Scheduler/actions/runs/38365367581) 的 GitHub Release 与应用商店发布均成功。AMD64、ARM64 镜像分别由 tc232、tc229 原生构建，推送并写入对应飞书表；安装包外层仅含 `app.tar.gz`，清单含原生 `oauth2.client`，路由为单个页面并带 `?v=0.0.9`。
- tc192、tc229 的 VOS 异步升级工作流均达到 `Completed`，应用详情均返回已安装 0.0.9。实际 VOS 页面复测：沿用平台登录后自动进入资源与任务页面，未出现 Scheduler 令牌表单；两台均显示真实资源、在线节点和已安装应用。节点名称从 VOS 设备信息读取：这两台的 `device_name` 均为空，分别回退到 VOS 主机名 `ubuntu`、`ictrek`；内部 Agent `node_id` 不再作为界面名称。保存了两台真实页面截图。tc192 起初复用了同日标签的旧镜像，显式拉取新 digest 并重跑 VOS 升级后，已在实际页面确认新名称。
- 两台 Controller 均连接专用 PGV 数据库，tc192 的旧 PGV 自定义管理凭据通过一次性受保护文件完成初始化，之后移除。两台资源采集后台服务均在线；tc192 未安装 Image Studio，Agent 采用只上报资源、不认领任务的空执行器配置。当前 VOS projects API 在目标版本报暂存 `.env` 不存在，故用本应用自带 Compose 模板部署后台服务；不声称该 projects API 已验证通过。没有修改 VOS 平台或 vos-cluster-manager 代码。
- tc229 的实际 Image Studio 入口完成两个 SD-Turbo CUDA 任务，输出两份真实 PNG；任务串行占用一个 GPU 槽，预约最终归零。实际 V-Router 本地 Qwen 模型请求成功；资源被许可或图像任务占用时返回 429。此项在 0.0.7 的同机 Controller 与业务验证包上执行，0.0.9 升级后两条完成任务仍在真实任务列表中；未为 0.0.9 重复生成图像。
- Image Studio `0.0.61-vscheduler.1` 与 V-Router `0.0.43-vscheduler.1` 是 tc229 定向验证包，不等同所有 profile 的正式业务应用发布。Cluster Manager 清单的跨节点自动关联及更多新机器的自动后台服务部署仍待实现。

## 节点健康、容量与 V-Router 接入顺序（2026-10-14）

- 本轮源码同步至 tc232 的 `~/dev/repos/V-Scheduler`，构建产物留在 `~/dev/build/V-Scheduler`。Rust 11 项单元测试、前端 4 项测试及生产构建通过。独立 PostgreSQL/Controller 端口上的 API 故障注入通过：离线、排空、执行器探测失败、Agent 遥测过期、常驻基线加预约后的容量已满、进度事件快照，以及心跳/租约失效进入 recovering/suspect；旧执行确认停止前不派发后续任务。隔离容器已清理，原有测试服务和已安装 VOS 未改动。
- 只读核对运行实例：tc229 的 V-Router 有字段结构可解析的非空调度配置，V-Scheduler 有 V-Router scoped principal 与本地推理 executor；tc192、tc232 的 V-Router 均缺调度配置，对应 V-Scheduler 也缺 scoped principal/executor。此项只证明配置存在与否，未在本轮用 V-ChatCut 的真实模型请求重新验证 permit。V-Router 目前在缺配置时沿旧路径直转，因此 tc192/tc232 的本地 V-Router 请求尚不能宣称受调度；启用需分别准备受保护配置并安排两服务重载、做本地请求/云端绕过与忙碌拒绝验证。

## 完整网关准入与系统余量（2026-10-14，0.0.11 发布门槛）

- tc232 新源码 Rust 13 项、Go 全包测试、前端 4 项与生产构建通过。网关契约覆盖原生 HTTP、SSE、Responses/Messages 转换、双向 WebSocket、异步终态缓存/用户隔离/重启恢复，未知模型、输入/资源参数上限、容量拒绝以及云端范围。网关模型请求饱和时 `/health` 可用，请求结束后容量恢复；multipart 资源参数也不能绕过预算。
- 真实 PostgreSQL API 验证：错误用户/地址不能借用任务预约，关联子调用总预算不超父任务；父任务终态保留 suspect 预约直到子调用停止，停止前不能派发重试。桥接许可仅移交给匹配的持久业务任务，许可历史按 app 隔离。
- tc232 隔离运行新版 Controller、Agent、V-Router 和只读共享模型的 Image Studio 执行端，完成真实 sd-turbo CUDA PNG，网关返回原异步工作协议，Scheduler 保留并核验桥接→task 移交，最终预约归零。同次验证通过排队、取消、Controller 重启、Agent 崩溃的独立 watchdog 与 journal 恢复；未重放创建，未修改已安装 VOS 应用。证据目录：`~/dev/build/V-Scheduler/e2e-1791944490755`。
- 初次真实测试暴露 GPU 遥测可能拖延 Agent 续租的问题。已将单一采样循环移到后台，限制 nvidia-smi 等待，保留采样原时间；遥测失效暂停新工作，独立续租不受采样阻塞。修正后上述真实链路与崩溃恢复均通过。
- 本轮是发布源码和包的验证，不是全部运行节点的升级验收。旧配置只有 default_local 的节点也须新增逐模型预算、executor upstream_urls；未配置节点升级到强制版后本地请求将明确拒绝。系统余量是保守准入保护，不是针对未纳管进程或错误模型峰值的硬隔离保证。

## 已安装应用完整调用链验收（2026-10-14）

- 实际安装版本：两台均为 V-Scheduler `0.0.12`、V-Router `0.0.43`。tc229 是 Jetson Thor，Scheduler 使用 `thor-spark`，Router 使用其架构 profile `arm`；tc232 是 AMD64 NVIDIA，两个应用均使用 `amd`。Router 不依赖 GPU runtime；两台正式 Scheduler 均使用 NVIDIA runtime。通过 VOS 应用详情、实际容器和驱动采样分别核验。
- 补齐测试机受保护的逐模型策略、固定资源模板及上游地址绑定，原配置先备份，没有把凭据提交到仓库。tc229 的旧配置还缺少桥接任务移交授权：只批准 V-Router 移交给既有 `image-studio.generate`，之后队列恢复执行，没有绕过资源预约。
- 两台实际 V-Router → V-Scheduler → Model Hub：Qwen3.5 2B 普通 JSON 和完整 SSE 均成功；BGE-M3 返回 1024 维向量。每次请求在调度账本中具有对应模型许可，完整响应后以停止证据释放。
- 真实网关请求的超预算参数在分配前返回 422；预占一个实际资源槽后返回 429。未确认停止的许可进入 suspect 并继续阻止计算，只有确认测试许可从未启动计算后才释放。测试结束没有遗留预约。
- 两台通过已安装网关完成 SD-Turbo 256×256、4 步 CUDA 生图并核验 PNG。创建响应后重启网关，不重放业务创建：tc232 从持久异步日志恢复轮询，执行端终态后释放；tc229 将桥接许可移交给已批准的持久任务，任务成功后释放。另创建独立测试任务验证取消，原应用等待停止后删除该测试任务，调度预约最终归零。
- 跨节点：tc229 使用同一已发布 ARM64 网关镜像启动仅监听回环地址的临时测试实例，通过临时 SSH 通道访问 tc232 的真实 Model Hub 与 Scheduler。Qwen 推理成功，许可计入 tc232 的真实节点并释放；占用资源槽后远端推理返回 429。这验证经该测试通道的跨机准入，不代表两台的生产网络已直通，也不代表已完成多节点统一控制器部署。
- 云端：同一临时网关调用真实外部 DeepSeek 模型。tc232 的受管 GPU 槽被测试许可占用时，云端推理仍返回 200，调度账本没有新增云端许可。临时网关、外部 API 凭据副本、测试 executor 与跨机通道均已清理。
- CPU profile 路径：AMD64、ARM64 分别使用已发布 Scheduler 镜像、独立 PostgreSQL 和显式 `runc`，不注入 GPU 设备或驱动库。在容器限制 1 CPU / 512 MiB 下，应用正常启动，自动上报宿主机逐核 CPU 与 RAM，GPU 列表为空，证明该路径不依赖 NVIDIA runtime。没有把两台正式 GPU 安装切换为 CPU profile。
- 以上是真实代表性调用和故障场景验收，并非模型目录中每个模型、任意上下文/输入大小或所有设备的峰值认证。此次本地模型策略限定输入与资源参数，实际验证使用短文本和上述小尺寸图像。两台应用最终健康，节点持续采集，无未释放测试预约。脱敏验收记录保存在测试产物目录 `~/dev/build/V-Scheduler/live-model-validation-20261014/`。

## 0.0.20 节点管理验收

- 使用现有 VOS App 只读链路核验 ModelInfer 节点清单和四个节点的监控接口，均返回有效数据。未部署第二套 Agent，未修改节点、监控或现有推理部署。此项只证明读取能力。
- 隔离 AMD 环境运行真实 Rust controller、PostgreSQL 17、统一网关和内部协议组件；四个 worker 身份位于同一构建主机，ModelInfer/模型执行为受控协议 fixture，不是四台 Spark 性能或真实远端控制验收。
- 覆盖上一版数据库迁移和任务历史保留、来源清单失败保留缓存、指标脱敏与过期、VOS 来源规划的权限/并发/重启恢复、规划不授予执行、预留控制返回 501。
- 内部协议覆盖 pending 身份不能执行、单次邀请与幂等恢复、真实受控任务执行、固定四节点许可整单预约/拒绝、单个非主节点阻塞、未知停止保持全部预约、撤销与预算冲突保护，以及网关与后端核验不重复扣减。在已同步源码的 Linux 构建机运行 `cargo test --manifest-path backend/Cargo.toml --locked --test node_management -- node_management_acceptance --exact --ignored --nocapture`。设置 `SCHEDULER_TEST_RUNTIME` 指向本地 Scheduler 执行环境镜像。旧版镜像标签无法证明旧库结构时，用从 `v0.0.19` 源码编译的二进制设置 `SCHEDULER_TEST_LEGACY_BINARY`，测试会检查数据库确实处于节点管理迁移之前。可用 `SCHEDULER_TEST_UI_DIR` 提供已构建界面，设置 `KEEP_TEST_SERVICES=1` 在测试通过后保留独立环境以便浏览器验收，发送 SIGINT 或 SIGTERM 释放容器。
- Rust 25 项单元测试和前端 10 项测试通过；前端类型检查、生产构建通过。桌面页面验证预算规划保存与重读，并检查简中、英文、繁中及手机宽度。
- ModelInfer 真实远端调度仍待 VOS App 管理适配器的执行、停止、租约和故障恢复验证；来源节点在此之前保持仅观察/规划，不宣称已受调度。

## 0.0.21 同日镜像缓存修复

- 实际 VOS 升级到 0.0.20 后仍只显示本机：安装 manifest 已是新版，但运行中的 `/discovery` 缺少新版能力、`/management` 返回 404。同期 ModelInfer 节点接口正常返回四台节点，排除来源缺失。
- 根因是同日日期标签复用，而 controller 没有继承 `pull_policy: always`。平台预拉取使用 `pull --policy missing`；已有旧镜像不会在该步骤更新。controller 现与 gateway 一样，创建容器时检查并拉取标签的当前镜像。
- 回归测试修复前四种 controller 服务均失败；修复后 11 项打包/依赖检查通过，实际 Docker Compose 对六种 profile 解析得到的服务均为 `pull_policy: always`。本次只改包配置，复用已核验的 AMD/ARM 镜像。
- 通过 VOS 应用商店升级接口完成实际 0.0.21 升级，继承原存储、运行配置和用户设置；升级前确认无未完成任务和资源预约。运行中的新版接口返回本机加四台 ModelInfer 来源节点，发现状态 ready；四台 GB10 的 CPU、内存、GPU 指标均有新鲜样本，实际提供的前端也包含节点管理与预算规划。
- 四台来源节点保持观察/规划状态。ModelInfer 的现有部署状态与节点分配保持一致；未安装额外 Agent、未改动远端推理部署。真实远端调度控制仍待后续适配器验证。
- [发布与应用商店 workflow](https://github.com/ictrektech/V-Scheduler/actions/runs/38760077103) 的 release、appstore 均成功；[v0.0.21](https://github.com/ictrektech/V-Scheduler/releases/tag/v0.0.21) 下载包的 SHA-256 与 GitHub asset digest 匹配，包内 controller/gateway 的拉取策略已核验。

## 2026-10-16：0.0.26 试聊与终态许可修复

- [v0.0.26 发布及商店 workflow](https://github.com/ictrektech/V-Scheduler/actions/runs/38843687553) 均成功；192、229、232 经 VOS 安装流程更新，profile 分别为 `l4t`、`thor-spark`、`amd`。每台六个容器健康，九项默认内外端点均可达，Ollama 仍使用对应平台原 `20261012` 镜像。
- 原共享目录原位保留：192 的 3 个原模型/18 个原文件、229 的 24/566、232 的 12/46，逐个检查原文件 inode、大小和修改时间，均保持一致。上述数量不包含验收临时模型。
- 229 默认 Qwen3:4b 流式请求实际收到思考字段和正文。旧界面忽略思考流，且等待阶段只有省略号；现显示阶段、耗时，识别思考而不当作正文，并报告流内错误及无正文结束。
- 实际复现客户端收到 `[DONE]` 后立即关闭、传输 EOF 尚未读取时，网关将已结束计算记为 suspect，后续请求被遗留预约阻挡。修复仅信任固定自带 Ollama 的完整 SSE 终态事件；残缺流、未到终态的断开和其他来源仍保留原停止确认要求。
- 三机分别完成两轮真实 SSE 请求，客户端都在 `[DONE]` 后直接关闭，每轮新增许可均为 released：192 使用小模型/受控输入，约 1.87/1.81 秒；229 默认输入约 61.10/10.41 秒；232 受控输入约 90.06/3.76 秒。首轮包含冷启动，不能据此承诺延迟。229 已安装页面另完成默认试聊约 16.20 秒并显示完整回答，浏览器无相关错误；当次浏览器经回环验收代理使用服务端身份，不代替 VOS iframe 登录流程验收。
- 232 升级曾因遗留旧 Scheduler 容器占用 `36005` 等端口失败，VOS 补偿撤销安装记录。核验其无活动计算后，仅停止这组孤儿容器并保留回滚，使用原卷、配置和共享目录经 VOS 重新安装，最终审计通过。旧 Model Hub 的两条真实计算未被停止；等待其自然结束及负载回落后才补完新网关调用。
- 上述证明涵盖本次故障、三个已安装 profile 和代表性真实调用，不构成任意模型/输入的峰值认证，也不表示其他客户端的新增自动绑定已发布。新应用绑定的模拟协议验收与真实校准状态见[固定应用绑定](application-auto-binding.md)。

## 2026-10-16：仓库下载修复源码验证（尚未发布）

- 相同 build host、相同 reqwest 与相同 ModelScope LFS 文件进行两轮对照：未设 User-Agent 时 CDN 返回 403；使用固定应用 User-Agent 时返回 206。仓库元信息和非 LFS 文件均可访问，不能把该故障归因为模型不存在或调度准入拒绝。
- 修复后在独立空目录运行真实 Rust 模型仓库服务：`huluxiaohuowa/rapidocr-ppocrv4-onnx` 全部 7 个文件约 3.01 秒 READY；`huluxiaohuowa/bert4ner-base-chinese-onnx` 全部 12 个文件（含 406,945,730 字节 ONNX 权重）约 40.33 秒 READY。下载过程执行文件大小与 SHA-256 校验，未修改三台机器的原共享模型。
- 下载错误现在保留安全分类，区分 HTTP 状态、网络/TLS、存储、校验和范围错误；不会输出带签名的重定向 URL、令牌或存储私有路径。Rust 测试与构建通过。本节仅证明修复源码，三台已安装的 `0.0.26` 尚不包含该修复。

## 2026-10-16：应用接入源码验收（尚未发布）

- 经用户明确授权，通过管理 API 保存并回读节点规划：192 CPU 4000→4500m；229 总 RAM 16384→20480 MiB，保留 6144 MiB 驻留基线。原规划私有备份，GPU 与安全余量配置未改。192 的 Music 仍受真实可用内存保护，不据规划调整宣称已通过。
- MusicGen-small：229 真实 1/10 秒 WAV、512 字符 prompt/negative 边界、卸载与运行中取消通过；232 真实 10 秒 WAV、512/512 边界及取消通过。清单分别匹配目标应用 `thor` / `amd-cuda` profile、实际 provider/线程和硬件；Image 使用自己的 `thor`，Desensitize 保留 `thor-spark`，不混用 Scheduler profile 名称。
- 229 新版 Controller/Gateway、独立 PostgreSQL 与最终 Music 镜像构成隔离真实链路，外层持有实际 Scheduler 的 12 GiB 许可：实际 VOS context 身份及目标安装 profile 核验、固定地址自动交接、业务直连与统一网关各生成真实 10 秒 WAV，每条调用恰好一笔停止后已释放的内部许可；duration=11 两条路径均在计算前拒绝。生产实例未替换。证据 `~/dev/build/V-Scheduler/actual-binding/246ce55a6a9b4c5dbb50f77e3def99a8/result.json`。
- HybRAG 推理身份的隔离验收使用真实 Controller、PostgreSQL 和内置 Rust 网关，以及模拟 VOS/HybRAG。覆盖可信回调、管理及图片接口权限、错误凭据拒绝、重启保留修订、卸载停用、重装轮换和旧 Model Hub 模式停用。在已同步的构建机上，设置 `SCHEDULER_TEST_RUNTIME` 为本地兼容的 Linux 运行镜像，确保默认的 `postgres:17-bookworm` 已拉取，或用 `SCHEDULER_TEST_PG_IMAGE` 指定已缓存的兼容 PostgreSQL 镜像。运行 `cargo test --manifest-path backend/Cargo.toml --locked --test gateway_identity -- gateway_identity_acceptance --exact --ignored`。设置 `CARGO_TARGET_DIR` 将编译产物放到 `~/dev/build/V-Scheduler` 下。
- AMD Rust 44 项及 Go 全包测试通过，新增 Voice 能力/模型输入限额、管理后预算匹配、目标应用 profile、Image 原生根地址和后台身份权限测试。新的 Voice 客户端边界、Image 原生异步绑定和 HybRAG 客户端仍待最终镜像联调；V-Sub 动态 namespace 协议亦须独立完成，不因此宣称全面迁移或最终发版完成。

## 0.0.27 统一模型仓库与会话修复（2026-10-16）

发布流水线 `38865702637` 的测试、GitHub Release 与 VOS App Store 均成功，发布包六种 profile 的镜像映射、公共目录参数、三个默认关闭的预热开关已核对。Rust 50 项、前端 17 项、AMD / ARM Go 全包测试及模型仓库 41 项隔离 API 验收通过；接口验收包括选中文件下载、追加、更新、续传重试、导入及推理后端管理。

192=`l4t`、229=`thor-spark`、232=`amd` 均安装 `0.0.27`，每台 6 个容器健康、9 组 Docker 别名与宿主端口通过验证，运行镜像与实际发布的 manifest/config digest 相符。各自原 Model Hub 公共目录保留，原模型/文件分别为 3/18、24/566、12/46；原文件 inode、大小和 mtime 均保留。关于接口仅输出镜像名与 tag。

三台旧版都曾将无效 VOS 会话误报为 HTTP 403 `FORBIDDEN`；更新后均为 HTTP 401 `UNAUTHENTICATED`。浏览器候选验证覆盖 HTTP 401 后重新获取凭据、宿主令牌轮换后持续轮询、无需页面刷新恢复连接，控制台无相关错误。真实非管理员仍受原权限检查。

229 使用试聊默认请求 `qwen3:4b` 连续两轮取得完整正文与 `[DONE]`；耗时 60.66 / 10.70 秒，正文 159 / 110 字符，各一份许可均释放。证据为 `install-20261016/v27-terminal-close-regression.json`。内置模型绑定缺失及时返回 503，资源忙及时返回 429，避免网关静默等待一至五分钟后撞客户端超时。

客户端可信绑定与实际任务范围见 [固定应用](application-auto-binding.md)、[V-Voice](v-voice-auto-binding.md)、[V-Sub](v-sub-auto-binding.md)及 [HybRAG](hybrag-gateway-identity.md)。192 Voice 的可用内存、232 现有 Model Hub QA 的 CPU 占用仍限制部分正向计算；容量拒绝与认证专项验证不计为原生模型输出通过。

## 2026-10-16：0.0.28 取消、原生停止确认与三机接入

[v0.0.28](https://github.com/ictrektech/V-Scheduler/releases/tag/v0.0.28) 的[正式发布与商店工作流](https://github.com/ictrektech/V-Scheduler/actions/runs/38873976361)均成功。192 使用 `l4t`、229 使用 `thor-spark`、232 使用 `amd`，各自六个服务健康，九组内部别名与宿主端口通过核验，实际镜像与发布 manifest/config 匹配。三台沿用原 Model Hub 公共目录，原有模型和文件保留；公共 ARM CPU VOS 使用 `arm-without-cuda`，原十项模型及公共目录引用保留。

试聊在流式和非流式请求期间显示“停止”，通过取消当前请求保留已返回内容并恢复发送。192 的真实网关流式取消后，内置 Ollama 通过原生停止屏障确认进程退出，控制器以 `builtin_ollama_native_stop_confirmed` 释放许可；随后重试返回 HTTP 200 和非空正文。其他应用、通用 vLLM 或未经确认的远端执行不继承该证明。隔离测试覆盖运行中拒绝停止确认、过期/错误回执不释放、未知执行保留预约及正常重试；AMD/ARM Rust 各 52 项、前端 17 项及对应 Go 测试通过。

229 已安装版本的三个原生后端分别完成对话、1024 维向量和重排，HTTP 200，每项恰好一份许可并正常释放。公共 ARM CPU VOS 的真实 2B 短文本请求返回完整终态及正文，耗时 64.19 秒；这证明该次调用完成，不代表 CPU 推理延迟已优化。ModelInfer 来源节点仍只观察和规划，未安装额外 Agent，未把四台 Spark 的内存当作宿主机可用内存。

HybRAG 0.1.71 的真实 VOS 登录、模型发现和专用网关绑定在三台均通过。运行中的后端与前端共六项镜像 manifest 与正式发布一致。逐模型实测如下：

| 主机 | 对话 | 向量 | 重排 | 许可结果 |
|---|---|---|---|---|
| 229 | 有正文，29.84 秒 | 1024 维，2.62 秒 | 有排序，8.26 秒 | 每项一份，全部释放 |
| 232 | 有正文，81.94 秒 | 1024 维，18.94 秒 | 有排序，58.30 秒 | 每项一份，全部释放 |
| 192 | 资源门禁 429，未启动 | 资源门禁 429，未启动 | 有排序，4.32 秒 | 拒绝项无许可；重排一份且释放 |

192 随后的只读核验显示可用内存约 3981 MiB、有效系统保留 2048 MiB、未释放许可为零。当前对话和向量模型批准的内存需求分别为 6254、3234 MiB，均无法满足当时的“需求加系统保留”准入条件；没有一次失败后旧许可永久占用的证据。未通过修改预算、改为外部资源或停止其他用户应用来绕过门禁。

脱敏发布与验证产物保存在维护端 `~/dev/build/V-Scheduler/releases/0.0.28/verification.json`，客户端结果保存在 `~/dev/build/vai-client-migration/evidence/hybrag-{192,229,232}-functional.json`。上表证明逐模型调用及调度交接。接入步骤统一维护在[统一接入指南](application-integration.md)。

### HybRAG 完整文档入库与 RAG 验收

229 的已安装 HybRAG 0.1.71 通过真实 VOS 登录创建本次专用知识库，上传合成文档，等待解析完成，检索命中该文档，再经实际 RAG 会话返回包含文档验证事实的回答。另检查 SSE 的 answer 本体为 180 字符并包含验证事实，未将引用区命中误算为生成回答通过。流程产生七份调度许可，全部正常释放。测试会话与知识库已删除，未修改用户默认模型或既有知识库。脱敏摘要为维护端 `~/dev/build/vai-client-migration/evidence/hybrag-229-rag.json`。此项为代表性文本入库与回答验收，不扩展为任意文件格式、输入规模或模型组合的认证。

### HybRAG 新旧模型入口共存验收

229 以正式发布的 HybRAG 镜像运行独立 PostgreSQL 和隔离 HybRAG 实例，复用原独立 Model Hub 的三个真实 Ollama 后端，启动独立旧 V-Router 0.0.44 镜像。隔离目录显式登记本次三项旧服务；同一 HybRAG 进程同时发现新旧模型目录，并通过真实 `/api/v1/models/{id}/debug` 完成旧路径对话、1024 维向量、重排，以及新 Scheduler 路径向量调用。四项均有实际输出、各一份许可且已释放；新旧密钥分别绑定，新的专用后台密钥未发送给旧 Router。脱敏证据为 `~/dev/build/vai-client-migration/evidence/hybrag-229-coexist.json`。

旧路径使用本次专属 submitter 和三个管理员批准的 executor，各自绑定真实旧后端地址与原有保守预算。`permit_executors` 仅授予验票能力，不代替申请方与 executor 的 `app_id` 匹配。未降低预算、未将本地计算声明为 cloud、未修改统一准入策略。测试实例只允许本次指定的旧 Router 目标；已安装用户实例对临时私网地址的 SSRF 拒绝保持有效。此项证明正式镜像的受控真实共存能力，不表示修改了用户当前默认模型或已安装实例的旧服务配置。

### 0.1.72 启动修复交付与最终回归

共存验收暴露了 HybRAG root 启动时 DuckDB 预装扩展缓存路径不一致的问题：镜像缓存位于 `/home/appuser/.duckdb`，root 使用 `/root/.duckdb`，会触发外网下载。修复仅补齐 root 的预装缓存，保留 DuckDB、XLSX 与访问控制。AMD、ARM 正式后端镜像均在禁止外网的 internal 网络、root 默认 HOME、扩展启用的条件下验证 spatial/excel 可安装及加载，真实 HybRAG 健康。修复通过 [0.1.72 正式发布](https://github.com/ictrektech/WeKnora/releases/tag/v0.1.72)与[发布工作流](https://github.com/ictrektech/WeKnora/actions/runs/38891867689)交付。

192、229 的 HybRAG 使用 `arm`，232 使用 `amd`，三台均为 0.1.72、installed、runtime_ready；这与 Scheduler 自身的 `l4t`/`thor-spark`/`amd` profile 分别选择。三台前后端共六项运行镜像 manifest 与最终发布一致，真实登录、模型发现、独立网关绑定及后台私钥不暴露均通过。229 已安装的正式 0.1.72 再次完成测试文档上传、解析、检索与含验证事实的实际 answer 事件，七张许可全部释放，测试会话及知识库删除。脱敏记录为 `~/dev/build/vai-client-migration/evidence/hybrag-229-rag72.json`。192 的实际容量限制仍按前表记录，不将拒绝冒充输出通过。

旧路径共存测试的最终只读清理确认：临时容器已移除、三个专用测试执行器已停用、专用服务身份已撤销、全部本次许可已释放。未改用户默认模型、原有知识库或原 Model Hub 模型目录。新旧入口的受控真实共存和已安装新入口的完整 RAG 均已验收。


## 2026-10-16 Rust unified-service candidate

Router is reimplemented in `backend/src/router/`; Scheduler, Router and model management share one Rust process. Each of the six package profiles selects four containers. Existing gateway/model-workspace DNS aliases, nine port mappings, retained gateway state and the installation-selected shared model directory remain compatible. The About dialog lists four actual images as name:tag and marks Router/model management as embedded components.

AMD and ARM each pass 77 Rust tests, including retained Go JSON state/zero timestamps, routing/circuit recovery, private ownership, multipart bytes, Responses/Messages tools and SSE, WebSocket frames/custom close codes, terminal/truncated/cancelled resource lifecycles and persistent consumable async receipts. Model management passes 41 isolated acceptance checks. The 16 packaging/helper tests and frontend tests/build pass. The actual unified-process API fixture passes identity matrices, CRUD/probes/registrations/resources, usage, all six documentation groups, PGV outage/restart and initial PGV unavailability. Browser checks cover all eight pages and shared About, four image rows without registry paths, model-workspace tabs, desktop/mobile and complete streaming/non-streaming chat without JS/request errors.

These candidate checks use isolated data and synthetic model/identity endpoints. Publication, named-machine upgrades and native model/stability results are recorded separately after execution.


### v0.0.30 publication and installed acceptance

[Workflow 38917627885](https://github.com/ictrektech/V-Scheduler/actions/runs/38917627885) completed both GitHub Release and VOS App Store publication. The downloaded `v_scheduler_0.0.30_pull.tar` has exactly one outer member, all six profiles select four containers, and each profile retains the original `ollama_server` image mapping. Both unified service images were pushed and their `v-scheduler` Feishu cells read back successfully.

| VOS test machine | Profile | Healthy containers | Original models retained | Original files retained |
|---|---|---:|---:|---:|
| 192 | `l4t` | 4 | 10 | 457 |
| 229 | `thor-spark` | 4 | 28 | 601 |
| 232 | `amd` | 4 | 18 | 484 |

Every machine is installed at 0.0.30. Original public-directory UUID/mount, model IDs and file inode/size/mtime were preserved; all nine internal alias/host-port pairs passed. Runtime image identities match the published manifests (Docker's containerd image store can report the manifest digest instead of the configuration digest). About returns four image name:tag entries and marks Scheduler's embedded components.

229 and 232 each pass actual QA streaming, BGE-m3 embedding and rerank calls with nonempty/valid native output and exactly one released permit per call. 192 passes a small installed QA model; BGE-m3 and rerank return the expected resource gate under its existing capacity/observed-memory limits. At measurement the model budgets were 3234 MiB and 2238 MiB, while observed free memory minus the 2048 MiB reserve was about 2199 MiB. These two 192 calls are **not** counted as successful inference. No capacity, safety reserve or model policy was weakened.

All three machines pass actual stream cancellation, native stop confirmation, permit release and a subsequent nonempty response. Their five-minute continuous probes completed 891 (192), 900 (229) and 882 (232) successful endpoint checks with four healthy containers, no OOM and no unexpected restart. This is a bounded five-minute check, not a long-duration soak. 229's installed HybRAG 0.1.72 also passed upload, parsing, retrieval and an answer containing the synthetic fact; its test session/knowledge base were deleted and all seven new permits released. All three machines passed unified-container restart recovery after the probes finished: original model workspace, version/profile, built-in model catalog and Scheduler API recovered.

After restart, all three installed HybRAG instances also passed existing gateway binding, real VOS login, built-in model discovery and service-key non-disclosure checks. No client default configuration was changed.


### v0.0.31 installed client compatibility

[Workflow 38923451687](https://github.com/ictrektech/V-Scheduler/actions/runs/38923451687) completed GitHub Release and VOS App Store publication. The downloaded pull package selects four containers for each of the six supported profiles. The existing build scripts published the AMD and ARM unified images and read back the Feishu component cells; Ollama images remain selected from the original `ollama_server` cells.

Actual V-ChatCut calls exposed a Rust Router regression: forwarding browser `Origin` caused Ollama to return 403, which the client labelled as an API-key failure. The same native request succeeded without `Origin`. The previous Go proxy stripped both `Origin` and `Accept-Encoding`; the unified Rust proxy now does the same for server-to-server HTTP/WebSocket forwarding. A rejecting fake native provider reproduces the failure before the fix and passes both streaming and non-streaming calls afterward. All 78 Rust tests pass on AMD and ARM.

192 (`l4t`), 229 (`thor-spark`) and 232 (`amd`) were upgraded through VOS to 0.0.31 with their original installation selections. Each has four healthy containers, matching published unified-image identity, all nine internal/host endpoint pairs, and four `name:tag` About entries. The original shared-directory UUID/mount and all model IDs/files were retained: 192 has 10 models/457 files, 229 has 28/601, 232 has 18/484. File retention checks compare inode, size and mtime.

The compatibility tests use installed clients, actual VOS login and native inference, with synthetic inputs and isolated temporary knowledge bases/jobs. They cover representative integration paths rather than every editor feature. Browser-header tests go through the unified gateway; direct client tests additionally cover native Music, NER/OCR and HybRAG indexing/retrieval/chat. Unsupported profiles and resource refusals are recorded separately from successful inference.


| Installed client / actual operation | 192 `l4t` | 229 `thor-spark` | 232 `amd` |
|---|---|---|---|
| V-ChatCut: VOS login, catalog, non-streaming and streaming QA | Pass | Pass | Pass after transient 429 retry |
| V-Voice: generated WAV and ASR transcript through the gateway | TTS resource gate (429); dependent ASR not completed | Pass | Pass |
| V-Sub: private worker, 20-second native ASR via gateway | Pass | Pass | No calibrated AMD private worker/model; unavailable |
| V-Music: real 10-second WAV, direct and gateway | No approved L4T binding (503) | Pass | Pass |
| Image Studio: asynchronous SD-Turbo PNG through gateway | Selected shared model not ready; unavailable | Pass, native job and Scheduler task succeeded | No approved AMD binding (503) |
| desensitize: native NER and image OCR replacement | Resource gate (429) | Pass | Pass |
| HybRAG: VOS identity, gateway binding and model discovery | Pass | Pass | Pass |
| HybRAG: upload → parse → retrieve → answer containing synthetic fact | Parsing failed, zero inference permits; not passed | Pass, seven permits released | Pass on retry, seven permits released; initial `WAIT_STOP_CONFIRMATION` recorded |

232's first V-ChatCut test received a transient 429 between sequential inference requests. A bounded five-second retry completed both responses with exactly two released permits. The test waits for native stop acknowledgement rather than assuming permit release is synchronous with the response body. HybRAG's first answer stream reported `WAIT_STOP_CONFIRMATION` after successful parsing and retrieval; its five acquired permits all released and its temporary session/knowledge base were deleted. These first-attempt failures are retained as integration limitations, even when a later retry succeeds.

Each machine passed a fresh bounded one-minute health probe during the client checks: 192 and 229 each completed 180 successful probes, 232 completed 177; zero errors, no new restarts/OOM, and four healthy containers. This is not a long-duration soak. No resource reserve, approved model budget, profile calibration or client default was weakened to obtain a pass. Test-created knowledge bases/sessions and image jobs are removed; unrelated user data and pre-existing tasks are preserved.

Private operational evidence is stored under `~/dev/build/V-Scheduler/compatibility-20261016-231300/` on the test hosts and the local development machine. `gateway-browser.json`, `post-clients.json`, per-case logs, `upgrade/audit.json` and `stability-0.0.31.json` retain distinct success, blocked and unavailable outcomes. Older baseline results remain separate from post-upgrade results; a zero script exit alone is not counted as native inference success.

232 subsequently passed the complete RAG retry: the returned answer contained the synthetic fact, all seven new permits released, and both test session and knowledge base were deleted. The transient first-attempt refusal remains recorded above. Final idle audits on all three machines found no active/suspect permits, running compute tasks, native active slots or model downloads.

### v0.0.36 publication and installed acceptance

[Workflow 39201212533](https://github.com/ictrektech/V-Scheduler/actions/runs/39201212533) completed GitHub Release and VOS App Store publication on its third attempt. The first two attempts never started a runner; after the repository became public, the original workflow successfully ran frontend/API checks, all 85 AMD Rust tests, packaging and publication. ARM host tests passed all 86 cases, including the bundled seven legacy Voice plus four bounded music model binding and installed-version gate.

The downloaded pull package SHA-256 is `3d1e9ec81c821ae4ced502e6aaa663c6321aeee3b6038ccddff457db120d61ee`. Its single inner archive, seven rendered core files, published AMD/ARM Scheduler tags and stable aliases passed inspection. Registry manifests and the exact Feishu component cells were checked independently.

| VOS test machine | Preserved profile | Original models/files retained | Healthy containers | Alias/host endpoint pairs | Successful 60-second probes |
|---|---|---|---:|---:|---:|
| 192 | `l4t` | 13 / 478 | 4 | 9 | 180 |
| 229 | `thor-spark` | 28 / 601 | 4 | 9 | 180 |
| 232 | `amd` | 19 / 491 | 4 | 9 | 174 |

All three actual installed versions and image identities match 0.0.36. Shared-directory UUIDs, storage paths and original file inode/size/mtime were preserved. About reports four image name:tag entries. All bounded probes passed without errors, new restarts or OOM; this is a one-minute check, not a long-duration soak.

232's first upgrade failed because three old Scheduler Ollama containers retained host port 12434. The failed workflow rolled back and deleted its installation record; a generic platform `installed` status was not counted as successful upgrade. After rollback completed, the three containers were confirmed idle and stopped. Recovery installation reused the verified original storage volume, shared directory, profile and saved configuration. Its workflow completed and the full version/image/file/endpoint audit passed. No model data or shared directories were removed.

On installed 0.0.36, 232 passes V-ChatCut non-streaming followed immediately by streaming, real V-Voice TTS WAV plus nonempty ASR, and V-Sub direct/gateway, oversize/settings rejection, native cancellation and worker-generation recovery. All eight permits released; the chat checks use no client-side retry. Evidence is retained under `~/dev/build/V-Scheduler/p0-20261019/`, with `upgrade36/`, `regression36-results.json` and `stability-0.0.36.json` kept separate from earlier releases.

The new Voice 0.0.21 CPU/music approvals still require that application's matching trusted installed version and advertised capabilities. Native calibration and this Scheduler release do not by themselves prove that Voice 0.0.21 has been packaged, deployed or accepted. Its final image and deployed API checks remain a separate delivery gate.

## P0 最终交叉验收（2026-10-19，Scheduler 0.0.36 / V-Voice 0.0.21）

V-Voice 0.0.21 的正式 Release 与商店发布成功，192、229、232 均通过 VOS 升级到该版本。实际 profile 分别为 `l4t`、`thor`、`amd`；Scheduler 分别为 `l4t`、`thor-spark`、`amd`。核验运行镜像、原生源码哈希、About 和前端版本，保留原共享目录、应用数据目录、CPU 模型选择与运行参数。Scheduler 模型文件仍为 192 的 13 模型 / 478 文件、229 的 28 / 601、232 的 19 / 491。

| 测试机 | 真实功能验收 | 最后稳定性 |
|---|---|---|
| 192 | Voice 直调/网关 TTS、ASR，512 字符 TTS / 20 秒 ASR 边界；连续试聊、停止后下一次调用；脱敏 NER、OCR；受限轻量 RAG；V-Sub 六项含取消与重启恢复 | 300.7 秒、1088 次成功探测，五容器健康，无新增重启/OOM/探测错误 |
| 229 | Voice 旧语音、说话人、网关 TTS/ASR；四个音乐模型实际 WAV、网关 FLAC；自动绑定完整 11 模型；真实 VOS UI 多语言、生成、播放、下载及边界拦截 | 至少 300 秒、21 次采样，五容器健康，无新增重启/OOM，预约归零 |
| 232 | Voice 同上六项正例及输入越界拒绝；V-ChatCut 连续 JSON → SSE；脱敏 NER、OCR；完整 RAG 精确事实验证；V-Sub 六项 | 300.2 秒、1144 次成功探测，五容器健康，无新增重启/OOM/探测错误 |

192/232 的原生无效输入不产生许可；网关校验拒绝涉及的许可全部释放。真实 RAG 测试使用独立测试知识库、会话和 agent，测试后清理，未删除用户模型。Orin CPU Voice 仅批准匹配校准的 Kokoro / SenseVoice，未将 Paraformer 或其他模型据此放行。

232 首轮 V-Sub 重启测试的脚本误将就绪期间 HTTP 503 当成终止错误；保留该失败记录，改为有界等待新 worker PID 与 generation 后，六项复测全通过。此修改仅属于测试脚本，没有降低应用预算或绕过准入。

音乐 HTTP 客户端断开时，服务保留许可直到原生工作退出，随后释放；后续请求实测成功。这不是立即终止原生音乐计算的保证。上述范围不包含 Image Studio 当前不可用的 P1 环境问题，也不代表未测模型或其他硬件 profile 已获批准。

## 0.0.37 接入地址与 0.0.38 未认领许可恢复（2026-10-19）

应用内「API 文档 → 应用接入 / 模型管理 API」、README 和统一接入指南均已区分正式、其他正式及兼容 host alias，覆盖 Compose 实际声明的全部 11 个别名与九组映射端口。0.0.37 曾在三台安装并通过地址、当前镜像、界面资源及原模型文件保留核验。

0.0.37 最后复测中，232 的 Voice 准入请求约八秒后返回 503，产生一条过期 suspect 许可。以专属普通数据库角色只读核验，该许可从未写入 `execution_id`；可信 Voice 0.0.21 在成功原子认领前不会启动模型推理。原始失败和数据库事实均保留，没有手动清除该许可。

0.0.38 加入严格限定的未认领直调恢复，不调整资源预算或放宽模型授权。常规 Rust 86 项通过；另在一次性 PostgreSQL 上实际执行恢复边界和并发认领集成测试：保留已认领、其他应用/模型/节点/上游、异步任务、关联/委派及未知元数据；认领先提交则不回收，回收先提交则迟到认领被拒绝。GitHub Release 与商店作业均成功（[CI 39215279435](https://github.com/ictrektech/V-Scheduler/actions/runs/39215279435)）。正式包 SHA-256：`688b765e6ab25e5ccfa32d5e65c82f3f1faf2fc4ee32475bf306ae2e73574c8d`。

| 测试机 | 0.0.38 当前验收 |
|---|---|
| 192 / l4t | VOS 升级 Completed，镜像、About、所有别名/九组端口及 13 模型 / 478 文件核验通过；完整六组 P0 回归全部通过、21 条新许可全部释放；300.6 秒 / 1088 次探测，五容器健康，无探测错误、新增重启或 OOM |
| 229 / thor-spark | 升级及 28 模型 / 601 文件保留核验通过；Voice 0.0.21 的语音/说话人、四音乐模型与网关格式、输入越界、断连后保留预约直到原生退出并释放、下一次生成均通过；301.91 秒 / 21 次采样，五容器健康、许可归零、无新增重启/OOM |
| 232 / amd | VOS 恢复安装 Completed，发布镜像、About、全部别名/九组端口及原 19 模型 / 491 文件核验通过；原未认领许可自动释放。Voice、连续 JSON → SSE 试聊、脱敏 NER、OCR、完整 RAG 精确事实及 V-Sub 六组回归通过，24 条新许可全部释放；300.8 秒 / 1144 次探测，五容器健康，无错误、新增重启或 OOM |

232 首次升级的停止旧容器活动五次超时，VOS 补偿撤销安装记录。内核阻塞日志早于此次升级，不能据此归因于 0.0.38。后续复查 Docker 查询和端口已恢复，核验没有运行计算后，仅停止原 Scheduler 四个容器，通过 VOS 应用商店恢复安装 0.0.38，沿用原存储卷、profile、公共目录引用和安装参数；未重启宿主机或 Docker，也未删除容器数据。原 suspect 许可由新版自动回收，证据为 `vvoice_expired_without_execution_claim`，没有手动清账。上述记录不把八秒 RPC 卡顿的底层原因视为已经查明，也不把未认领恢复推广到已经启动的计算。

192 / 229 仅清理可重建的编译缓存及 Docker 未使用构建缓存，未删除模型权重、应用数据卷或回滚镜像。

## 0.0.40 单一正式 host alias（2026-10-19）

统一容器正式名称统一为 `v-scheduler`：`8080` 为模型与网关 API，`38120` 为调度管理，`6005` 为模型仓库。其余七个统一容器名称全部标为兼容别名，仍可访问；三个独立 Ollama 保留各自名称。新应用和已有应用后续适配均推荐使用 `v-scheduler`。应用内四个 API 文档标签页、README、统一接入指南、模型下载示例及包内三种语言安装说明保持此规则。网关总览与 API 文档复用运行时地址数据，外部端口读取当前安装配置。

代码改动的 Rust 常规测试 86 项、前端测试 23 项、类型检查和前端构建通过。AMD / ARM 镜像均完成发布及飞书记录回读。0.0.39 发布界面与地址修复；0.0.40 仅补齐包内安装说明，复用同一组已验证镜像。0.0.40 的 [Release 与商店工作流](https://github.com/ictrektech/V-Scheduler/actions/runs/39225456391)均成功，正式包 SHA-256：`ffa4406dc72382b474d94701ae9aae66a124ab76e3ff5e66ee9ee6483be9d539`。实际包校验单一内层归档、模板替换、必需文件与三种语言的新旧地址。

在 232 实际安装的页面通过只读本地转发逐项切换四个 API 文档标签页，核验正式/兼容分类及推荐说明，中英文均通过；最终 0.0.40 页面和全局「关于」核验通过，关于显示应用版本与四项 `name:tag` 镜像，无完整仓库 URL。桌面截图、页面文字与无 error/warn 的浏览器日志已保存；未将静态 bundle 检查替代页面验证，也未据此宣称完成移动端或长期稳定性测试。

192、229 的首轮固定模型请求紧接启动返回 404；后续发现目录可见后，使用相同正式入口复测，普通及 SSE 响应均含正文、SSE 完整结束且预约释放。首轮响应正文未保留，不将其底层原因写成已证实。232 的首次升级在 `compose-start` 失败，VOS 补偿撤销记录；核验旧实例空闲后，仅停止原 Scheduler 四个容器，使用原卷、配置及共享目录通过 VOS 恢复安装，没有重启宿主机、Docker 或删除权重。完整 P0 功能与五分钟稳定性结果保留在前述 0.0.38 验收中，本次针对地址、文档与同镜像包升级执行下列复测。

| 测试机 / profile | 保留模型 / 文件 | 正式入口普通 / SSE 响应 | 最后健康检查 |
|---|---|---|---|
| 192 / l4t | 13 / 478 | 均有正文，2.89 / 2.5 秒，两条新许可释放 | 60.6 秒、220 次成功探测，五容器健康，无错误、新增重启或 OOM |
| 229 / thor-spark | 28 / 601 | 均有正文，33.1 / 1.61 秒，两条新许可释放 | 60.5 秒、228 次成功探测，五容器健康，无错误、新增重启或 OOM |
| 232 / amd | 20 / 500 | 均有正文，50.49 / 2.03 秒，两条新许可释放 | 60.3 秒、228 次成功探测，五容器健康，无错误、新增重启或 OOM |

三台实际镜像与发布的 manifest/config 相符，原 profile、存储位置及共享目录引用保留，正式入口与全部兼容入口均通过 HTTP 检查。232 的表格基线为本轮升级前已存在的 20 模型 / 500 文件，包含此前 19 / 491 的原文件；未删除或重新下载原权重。操作证据位于维护端 `~/dev/build/V-Scheduler/p0-20261019/`，`final38-*` 与 `final40-*` 分开保存，避免把不同版本的测试混为同一轮。

## 历史模型仓库合并验收（0.0.23）

原 `model-hub-merge.md` 的发布记录归并至此；当前功能与入口以[模型管理](model-management.md)和[统一接入指南](application-integration.md)为准。0.0.23 完成原模型 registry、flock、选中文件下载/追加/恢复、导入回退及共享目录接管；原文件 inode 与内容保留。使用原 Ollama 子模块和 Feishu `ollama_server` 列，无独立 Python/React 服务或重复试聊。

当次 AMD/ARM Rust 各 34 项、模型 API 生命周期各 46 项、Vue 10 项、打包 15 项通过；浏览器覆盖文件选择、推理卡片、统一文档、三语言与全局关于。属于隔离 fixture 验证，未证明已安装机器或 DGX 原生推理。当前版本的回归结果应另记，不沿用这些旧数量。

[0.0.23 Release](https://github.com/ictrektech/V-Scheduler/releases/tag/v0.0.23) 对应 Actions `38834563141`，Release 与 Store 成功，包 SHA-256 `c5b169dc19861abc66470abb0a0fb9b4557f8790e5e84774f62af4f60d97b7ac`。0.0.22 因飞书链接单元格解析而未发布；已修为读取 `text`，没有修改共享表格。共享目录与回退边界继续见[统一应用](unified-application.md)。

## 2026-10-20 就绪、准入错误与地址迁移回归

候选代码在原生 AMD / ARM 分别通过 92 / 93 项 Rust 测试（各另有一项需独立 PG 环境的测试）；该 PG 测试已在一次性 PostgreSQL 18 中单独通过，覆盖 0.0.21 / 安装参数迁移版 0.0.22 的未认领许可恢复、幂等和并发认领屏障。打包契约 16 项通过。

真实 Rust 进程完成延迟模型发现、目录就绪、后端故障与恢复循环，存活检查独立；准入响应正文卡住的回归用例先在旧代码四秒超时，再在修复代码三秒内返回明确错误。统一 API 隔离验收覆盖身份、私有注册、SSE、PG 故障隔离和恢复；模型仓库 41 项下载/更新/导入/接管检查通过。浏览器候选 UI 以合成状态验证中英文初始化、后端不可用提示和恢复后的清除；未用这些 fixture 代替测试机真实推理验收。

地址迁移使用固定来源白名单、能力协商和原凭据递增 revision；不以 DNS 名称变化扩大执行权限或资源预算。V-Voice 0.0.22 只改变安装参数并复用经核验的六个 0.0.21 原生镜像；实际发布包、安装版本和运行配置的最终核验见下节。

## 0.0.41 发布与三机回归（2026-10-20）

[0.0.41 发布与商店工作流](https://github.com/ictrektech/V-Scheduler/actions/runs/39353703170)成功；官方包 SHA-256 为 `423bd53e044ee5f0ddb332a231649e43a8e6cbff20e3b6a6ee2756d75b0c0f39`。AMD / ARM 统一镜像分别为 `amd_20261020` / `arm_20261020`，原 Ollama 镜像沿用已发布的各 profile 版本。实际包和运行容器均核验正式 / 兼容别名、九项内外映射端点、中文 / 英文地址数据以及全局关于中的四项 `name:tag`。

同批客户端发布并经 VOS 安装流程升级：V-Voice [0.0.22](https://github.com/ictrektech/V-yovoice/actions/runs/39355088938)、V-Sub [0.0.8](https://github.com/ictrektech/V-Sub/actions/runs/39355955191)、V-ChatCut [0.0.29](https://github.com/ictrektech/V-ChatCut/actions/runs/39355954882)、HybRAG [0.1.74](https://github.com/ictrektech/WeKnora/actions/runs/39358968034)。各工作流的 GitHub Release 与应用商店发布均成功。V-Voice 六个原生镜像与 0.0.21 完全一致；HybRAG 的 DocReader、沙箱、Redis 和 Neo4j 镜像引用与 0.1.73 一致。V-Sub、V-ChatCut 和 HybRAG 受影响镜像已完成发布、飞书回读和安装后 registry manifest/config 对照。

| 测试机 | Scheduler / Voice / Sub / ChatCut / HybRAG 原 profile | 保留模型 / 文件 |
|---|---|---|
| 192 | l4t / l4t / l4t / l4t / arm | 13 / 478 |
| 229 | thor-spark / thor / thor / thor-spark / arm | 28 / 601 |
| 232 | amd / amd / amd-cuda / amd-with-cuda / amd | 20 / 500 |

三个节点均保留原安装参数、存储路径和公共目录引用，没有重下载或替换原权重。真实统一入口普通 / SSE 请求均返回正文及完整终态，每次调用只产生一份许可并释放。三机 V-ChatCut 登录、模型发现、普通与流式调用通过；V-Sub 直调、网关、输入边界、设置变化保护、取消后原生进程停止及 worker generation 重建通过。新 worker 等待可信绑定时的精确 503 先确认没有新增许可，再在绑定完成后发起计算，不把未知执行错误作为可盲目重放的请求。

V-Voice 三机 TTS / ASR 真实输出通过。192 / 232 另完成直调与网关、512 字符 TTS、20 秒 ASR，共六项正向许可，以及六项越界 / 非校准设置拒绝；直调负例不预约，网关负例释放已取得的许可。资源分别为 1792 / 4096 MiB、GPU 0。Thor 四项原生音乐审批及正式地址绑定保留；本轮没有重新生成全部音乐模型，不把旧版本的音乐音质或峰值测试冒充新测量。

HybRAG 三机真实 VOS 登录、私有网关身份、入库、解析、检索与 RAG 答案包含合成事实均通过；临时知识库、会话及轻量测试智能体已清理，许可全部释放。192 使用原有已校准轻量 QA / 向量配置；229 / 232 另通过 QA、向量、重排调试。新建 `v-scheduler` 正式地址模型的实际回复、模型删除与原模型 ID 集合保留通过。232 一次冷重排调试触发客户端 60 秒截止时间，许可释放；保留该次记录后，三类调试复测均成功，不将冷加载延迟写成容量拒绝。正式 RAG 结果独立记录。

### 升级失败、重试与数据恢复

平台侧补丁在 232 单独验证：完整 Rust 测试 4332 项通过、6 项跳过。就绪收敛核对最新安装快照；旧 project 清理不影响新 project 或共享目录；失败补偿保留 Error 安装记录及参数。兼容启动兜底增加连续状态观察，拒绝启动后异常退出，保留退出码 0 的一次性任务语义。真实临时 VOS 应用完成“失败升级 → 可见 Error → 同版本重试成功 → 原配置 / 数据标记保留 → 卸载清理”，不是仅凭模拟测试或 start 退出码报告成功。

232 更换平台后台时核验环境变量、挂载及其他 22 个应用状态保留；未重启宿主机或 Docker。192 / 229 的平台后台保持原安装版本，应用均通过 VOS 升级。该平台补丁不属于 V-Scheduler 应用包；不能把应用升到 0.0.41 等同于其他设备也已更新平台后台。

229 的 HybRAG 重启暴露 Redis AOF 格式错误，应用因 Redis 未启动而失败。先用只读原件和隔离副本复现；标准截断方案未用于实际数据。仅移除命令边界之外的无效零填充，完整命令与事务保持，Redis 校验和隔离启动通过；保留原始目录后启用验证副本，再通过 VOS 原参数安装及实际 RAG 验收。未据此认定填充产生的时间或底层原因。

### 验收边界与最终稳定性

旧兼容应用按已配置范围单列：NER / OCR 三机通过；独立 V-Music 在 229 / 232 生成有效 WAV；Image Studio 在 229 生成真实 PNG 并删除本次任务。192 的独立 V-Music 缺少绑定、Image Studio 缺少 SD-Turbo 权重；232 的 Image Studio 缺少匹配绑定。这些组合保持拒绝，不记为输出成功，也不静默下载权重或借用其他 profile 审批。

最终五分钟窗口检查每机 13 个本批应用容器、目录就绪、活动 / suspect 许可及重启 / OOM。192：300.13 秒、60 次采样；232：300.57 秒、57 次采样，均健康且无窗口内重启、OOM 或遗留预约。229：300.15 秒、60 次采样通过。每机统一 Scheduler 镜像及九个客户端组件均与当前 registry manifest/config 匹配；三个 Ollama 原镜像 ID 在升级前后保持一致。此为有界回归与稳定性检查，不是所有模型、任意输入或长时间浸泡认证。

HybRAG 接入改动经当前主分支合并结果的 Go race、完整前端构建、真实组件交互、九项启动配置测试及 GitHub 格式 / vet / 测试 / lint / Docker 检查后，[PR 1](https://github.com/ictrektech/WeKnora/pull/1) 已合并。0.1.74 的公开 tag 与已核验发布基线未移动，不将主分支并行上游功能声称为本次已部署内容。

删除已被统一指南和本验收记录替代的模型仓库合并旧文档、会话迁移协同契约；当前操作统一从[应用接入指南](application-integration.md)进入。原始证据按版本保存于维护端 `~/dev/build/V-Scheduler/p1-20261020/`，与此前 P0 记录分开。

## 推理排队、模型驻留与服务关联候选验收（2026-10-20）

本节记录功能候选的源码和隔离运行验收，安装发布结果另行记录，不将模拟后端当成实际模型输出。

- AMD Rust 98 项、ARM Rust 99 项通过，各保留 1 项需专用数据库的历史跳过项；Vue/HTTP/流解析等 23 项、类型检查和生产构建通过。
- 实际统一 Rust 进程与独立 PostgreSQL 的 45 项新增场景通过：交互/后台优先级、等待老化、原生任务领取、队列身份隔离、提前取消、八条后台等待不占满执行槽位、原始请求不重放、空闲模型预算保留、同模型流式复用、模型切换、卸载失败保留 suspect、原生恢复、策略持久化、服务卡片准入预热和停止，以及旧客户端直接申请许可时协调卸载、驻留模式未传排队头的并发请求自动等待、显式 0 保持立即拒绝及独占执行；运行中禁止删除、下载期间禁止新推理、更新前确认卸载及预算刷新、删除后立即移出网关目录。
- 统一 API／身份／PGV 故障恢复回归通过。模型仓库 41 项通过，覆盖旧目录接管、选中文件及追加、更新失败保留旧版本、归档、任务和服务接口；发布脚本六种协议模拟场景通过，没有在构建机执行真实 Git 操作。
- 232 使用现有 Ollama 镜像及原共享目录的只读挂载，在独立网络、数据库、限额 CPU 容器中完成真实 `qwen3.5:2b` 普通与 SSE 输出，两次使用同一驻留预约；空闲策略关闭后原生运行列表清空，控制器取得原生停止屏障证明后释放预约。原安装实例启动时间未改变。重复验证一次普通 / SSE 分别约 5.98 / 1.44 秒；宿主文件缓存已热，不将此作为冷启动性能基准。更早的首次请求约 57.74 秒。
- 浏览器候选使用合成 API 数据，桌面 1440×1080 与移动 390×844、简中/英文/繁中交互通过，覆盖驻留设置保存、所选文件范围提示、精确权重关联、等待项取消、试聊排队和停止、统一指南及全局关于的四项 `name:tag`；未发现相关页面异常或控制台错误。此项不代替已安装 VOS 登录与原生业务验收。

驻留最多保留一份空闲预约，继续占用完整保守预算；配置就绪不等同当前容量可用。外部后端驻留由其运行时负责，真实远端节点控制仍不在本轮范围。原始证据保存在维护端 `~/dev/build/V-Scheduler/features-20261020/`。


## 0.0.45 发布与实机验收（2026-10-20）

[发布与应用商店流水线](https://github.com/ictrektech/V-Scheduler/actions/runs/39395161254)均成功。[官方安装包](https://github.com/ictrektech/V-Scheduler/releases/tag/v0.0.45) SHA-256：`17a139769174a9ca45613bb32f36dfaf7c091491a19d86a0eb7a04f84f3f882b`。已核验外层仅一个 `app.tar.gz`、必需文件齐全、模板与镜像引用已渲染；安装后统一镜像与发布的 manifest/config 摘要对应。三个原 Ollama 镜像 ID 均未变化。

真实 VOS 验收补齐两条隔离测试不足的路径：管理员权限从现有 `/v1000/user/check` 可信校验取得，不能从 OIDC 用户名推断；开启驻留时，已验证身份调用内置 Ollama 且未提供排队头，默认最多等待 30 秒，以协调既有应用的并发和模型切换。显式等待 0、关闭驻留、匿名和其他后端保持原行为。所有路径仍执行原有预算、身份、节点及原生停止屏障检查，没有用重放推理或放宽资源限制取得成功。

三机均通过 VOS 应用升级，保留原 profile、安装参数、公共目录引用、权重文件、正式/兼容别名、九项映射端点和关于中的四项 `name:tag`。应用内简中/英文/繁中指南的实际运行资源包已核验包含新的默认等待规则。

| 测试机 | 原 profile | 保留模型 / 文件 | 实际新增功能 | 五分钟稳定性 |
|---|---|---|---|---|
| 192 | l4t | 13 / 478 | 8 项通过 | 300.14 秒 / 60 次采样 |
| 229 | thor-spark | 28 / 601 | 8 项通过 | 300.15 秒 / 60 次采样 |
| 232 | amd | 20 / 500 | 8 项通过 | 300.32 秒 / 58 次采样 |

每机八项实际功能检查包括普通回复、SSE 正文及完整终态、同模型复用单份完整预约、共享权重到网关及调度绑定的可调用状态、提前取消不产生新计算、等待项不遗留，以及原生卸载确认后释放全部预约。驻留策略在测试后恢复到原 60 秒。每机 13 个相关应用容器在独立五分钟窗口内均无重启、OOM 或遗留活动/suspect 预约；此为有界检查，不是长期浸泡或所有模型的性能认证。

229、232 的 V-ChatCut 登录/模型发现/普通与流式调用、V-Voice TTS/ASR、V-Sub 直调/网关/输入边界/配置保护/原生取消/worker generation 恢复，以及 HybRAG 入库/解析/检索/答案均通过。HybRAG 在默认驻留 60 秒下验证多模型并发交接，最终答案包含合成校验事实，每机六份许可全部释放；本轮的知识库、会话已删除。未更换这些客户端的版本或配置。

192 的 V-ChatCut、轻量已校准 QA/向量 RAG 和新增调度功能通过；语音及字幕正向复测没有计作通过。语音请求时观测可用内存 3820 MiB，已批准的 TTS 预算加有效安全预留需要 3840 MiB；字幕请求时可用 3793 MiB，需要 4096 MiB。语音的直接准入诊断确认 `WAIT_MEMORY_HEADROOM`，拒绝后没有活动或 suspect 计算遗留。没有降低预算/安全预留、停掉其他应用、删除现用模型或绕过准入。该机需在内存余量恢复后补跑这两项正向验收；此前版本的正向结果仍按原日期保留，不能代替本轮结果。

原始分版本证据保存在维护端 `~/dev/build/V-Scheduler/features-20261020/`，最终三机汇总为 `final-acceptance45.json`。源代码、镜像/飞书记录、官方包、实际安装与功能/稳定性证据分别核对，未把触发打包或模型列表可见当作推理成功。

## 统一应用生命周期接入验收（2026-10-21）

本次新增调度命名空间 `/integrations` 登记/查询/安全注销、应用周期心跳及同步 permit 停止请求/回执。复用已有节点采集、批准预算、原子验票与异步任务取消；不新增容器或要求用户部署 Agent。已有自动绑定兼容保留。

- AMD Rust 98 项、ARM Rust 99 项通过，各有 1 项既有专用数据库测试忽略；前端 23 项、类型检查及生产构建通过。
- 应用注册与停止流程使用 `cargo test --manifest-path backend/Cargo.toml --test application_lifecycle -- --ignored`，在安装了 Docker 的构建主机上运行。设置 `SCHEDULER_TEST_BINARY` 指向已构建的 Scheduler 二进制，`SCHEDULER_TEST_RUNTIME` 指向预载的运行环境镜像，必要时通过 `SCHEDULER_TEST_PG_IMAGE` 指定预载的 PostgreSQL 镜像。用独立数据库验证预算审批、节点与应用心跳、应用隔离、重启后重投停止指令、拒绝迟到认领和无效停止回执、释放幂等及安全注销。该用例以合成执行回执验证控制器的协议。
- 既有 `e2e-inference-management.py` 的 45 项排队、默认驻留、并发交接、停止证明及权重更新/删除保护通过；`e2e-api-contract.py` 的统一身份、协议与故障恢复通过；`e2e-model-hub.py` 的 41 项通过。
- Browser 插件未提供，使用构建主机已有 Playwright/Chromium 验证真实编译界面和合成 API：1440×1080 与 390×844、简中/英文/繁中，节点/应用/预算同屏、点击停止后保持待核验、统一指南和新旧地址可见，无页面运行错误。截图留在本任务构建目录，不加入源码。

本次不宣称其他应用已经全部切换新协议；未注册唯一停止适配的执行返回 `STOP_ADAPTER_NOT_REGISTERED`，不会强行杀进程或释放预算。四台 Spark 的 ModelInfer 管理适配仍须完成真实执行、停止和故障恢复验证；观察节点不作为可预约资源。发布不增加 DGX Agent，不改旧共享模型目录和原生 Ollama 镜像。

### 0.0.46 正式发布与包核验

[Release v0.0.46](https://github.com/ictrektech/V-Scheduler/releases/tag/v0.0.46) 与 VOS 应用商店发布均已成功，[流水线 39521971462](https://github.com/ictrektech/V-Scheduler/actions/runs/39521971462) 的 release/appstore 两个任务均通过。官方下载包 SHA-256 为 `4bc5231ad208bd5a2589f0f715e6ab680a96eee427ecf28ccd0107c0d8f2d4a9`，与 GitHub 资产摘要一致。

AMD / ARM 核心镜像分别为 `amd_20261021` / `arm_20261021`，推送后均完成飞书对应平台列写入和回读；仓库清单摘要分别为 `f71ec47ff29270faa5190f8275e8ab1c397262fb863e5a159a15416e639a5724`、`e931308b254fe63e19824d369e59c04d659cc59a8e232874db5a3d99696d6f5a`。从两个正式镜像提取的实际发布二进制，分别再次通过 44 项统一生命周期检查，而非只验证 debug 构建。

正式包仅包含一个 `app.tar.gz`；六个 profile 各选中四个容器、九组映射端口，新旧 host alias 均保留，核心镜像与对应架构记录一致，没有未渲染占位符。安装参数与 0.0.45 保持一致，模型共享目录选择及三个默认关闭的预热开关保留。本轮为发布二进制/隔离协议与界面验收，不将其描述为四台 Spark 原生控制或所有旧应用切换新协议的实机验收。

## 0.0.47 与兼容执行端交付（2026-10-21）

本轮将统一生命周期协议接入 V-Voice（含音乐执行）、V-Sub、Desensitize 和 Image Studio。执行端使用可信自动绑定中的 `lifecycle_protocol_version: 1` 登记已有批准执行器并定时上报，不增加 Agent 容器或要求用户手工安装服务。V-ChatCut 与 HybRAG 继续作为网关消费者，避免重复登记和双重预约。

停止请求只记录意图，仍占用完整预算。执行端以独立执行身份、令牌和 nonce 确认原生进程退出及权重卸载后才释放；私有回执持久化、重启重投及已释放回执清理均包含在本轮协议中。没有通过降低预算、缩减安全预留或强制释放未知执行取得通过结果。

### 发布与包验证

| 应用 | 正式版本 | 发布流水线 |
|---|---|---|
| V-Scheduler | [0.0.47](https://github.com/ictrektech/V-Scheduler/releases/tag/v0.0.47) | [39525746881](https://github.com/ictrektech/V-Scheduler/actions/runs/39525746881) |
| V-Voice | [0.0.23](https://github.com/ictrektech/V-yovoice/releases/tag/v0.0.23) | [39527615775](https://github.com/ictrektech/V-yovoice/actions/runs/39527615775) |
| V-Sub | [0.0.9](https://github.com/ictrektech/V-Sub/releases/tag/v0.0.9) | [39527829204](https://github.com/ictrektech/V-Sub/actions/runs/39527829204) |
| Desensitize | [0.0.50](https://github.com/ictrektech/desensitize/releases/tag/v0.0.50) | [39527852117](https://github.com/ictrektech/desensitize/actions/runs/39527852117) |
| Image Studio | [0.0.66](https://github.com/ictrektech/image-studio/releases/tag/v0.0.66) | [39527831414](https://github.com/ictrektech/image-studio/actions/runs/39527831414) |

五项 GitHub Release 与 VOS 应用商店发布均成功。Image Studio 前两次因 GitHub 计费在启动运行器前失败，恢复后重试同一版本，第三次成功，没有另升版本或手工替代打包。五个正式包均核验结构、模板渲染和 GitHub 资产 SHA-256；四个执行端包均依赖正式 V-Scheduler 0.0.47。

四个执行端各六种 profile 的受影响镜像均推送并完成飞书对应平台列回读及仓库清单核验。仅应用层变更复用明确指定、已发布的同 profile 原生运行时，保留原生库和已校准参数；实际镜像内生命周期测试均通过。源代码回归包含 Voice Python 173 项、Desensitize 58 项、Image Studio 92 项及 140 个子测试、V-Sub 21 项专项测试、Voice 全部 Go race 检查、前端 23 项及生产构建。两个架构的正式 Scheduler 二进制各通过真实 PostgreSQL 支持的 48 项生命周期协议检查；这部分受控原生服务测试与以下实机业务测试分别记录。

### 已安装业务实测

三机均已安装上表五个正式版本。232 的 Image Studio 首次商店下载活动长期无进展，VOS 取消请求未使其结束；仅通过 VOS 终止本次下载 workflow 后重试同一版本，随后完整升级成功，没有重启宿主机或手工替换容器。三机通过 VOS 应用升级接口保留原 profile、安装参数和公共模型目录；V-Scheduler 仍为四个容器，正式 `v-scheduler` 与旧兼容别名、九组外部端点和关于中的四项 `name:tag` 均保留。模型/文件数量分别为 192：13/478、229：28/601、232：20/500。旧 V-Music 安装及数据保留，新音乐链路在 V-Voice 中验证。

| 应用 profile | 192 | 229 | 232 |
|---|---|---|---|
| V-Scheduler | l4t | thor-spark | amd |
| V-Voice | l4t | thor | amd |
| V-Sub | l4t | thor | amd-cuda |
| Desensitize | l4t | thor-spark | amd |
| Image Studio | l4t | thor | amd-cuda |

- 三机实际通过应用登记、节点/应用独立心跳推进、批准预算核验，Voice TTS/ASR、字幕直接/网关调用、OCR/NER、V-ChatCut 普通/SSE 输出和语音网关调用。停止测试观察到活动执行、停止意图仍保留预约、原生退出/卸载证明释放，以及停止后下一次真实调用成功。
- V-Sub 三机通过真实原生 PID/启动身份的取消及调度停止、超预算提前拒绝、设置变更失配拒绝与恢复、worker 重启后 generation 恢复。只清理本轮合成上传和项目。
- 229 的 V-Voice 音乐通过原生子进程停止、证明释放和随后实际音频生成；Image Studio 通过真实 sd-cli 进程取消、任务移出活动视图，以及随后再次生成有效 PNG。
- 229 与 232 的 HybRAG QA、1024 维向量、重排和完整文档 RAG 均取得实际输出。232 重排首次冷调用超过消费者 60 秒超时，许可正常释放，重试成功；记录首次失败，不将重试解释为首次原因已修复。完整 RAG 各产生六份许可并全部释放，临时知识库和会话删除。
- 192 的标准 HybRAG QA/向量预算在当前内存余量下被正确拒绝；原有轻量模型完成上传、解析、检索和回答校验。轻量模型首次抄写含数字校验码有误，换成单词事实后语义校验通过，不能把轻量链路等同标准模型全部通过。
- 192 的 Image Studio L4T 和 232 的 AMD CUDA 没有对应的正式图像校准预算，未自动获得执行绑定，不能计作图像生成或停止通过；未借用 Thor 预算。192 另缺本轮 SD-Turbo 测试权重，请求在创建任务/原生进程前返回 409；232 在同一阶段返回缺少模型绑定的 503。应用升级成功与模型执行就绪分别记录。

实际安装界面通过已有 Playwright/Chromium SDK 验证刷新、全局关于、正式/兼容地址、应用内接入指南，以及简中/英文/繁中、1440×1080 与 390×844。测试运行时挂载主机 CJK 字体，避免浏览器测试镜像缺字体造成方框；没有替换实际 API。直接打开内部页面会产生一个 `/favicon.ico` 404，单独记录为非阻断静态资源告警；没有其他页面运行或控制台错误。

192、229、232 分别完成 302.21 / 303.07 / 307.26 秒、各 38 次稳定性采样，覆盖 17 / 18 / 17 个相关容器：健康、无重启/OOM，节点及应用心跳新鲜，结束时无活动或 suspect 许可。229 四个执行应用已登记；192、232 各三个已批准应用登记，图像未批准限制如上。三机四个执行端的已安装生命周期源码 SHA-256 均与本轮交付源码一致。

原始配置、令牌、执行证明和详细日志仅保存在维护端私有目录 `~/dev/build/V-Scheduler/client-lifecycle-20261021/`，不提交源码。


## 2026-10-21 优先级与协作抢占：发布前验证

- 实际 Rust 控制器与 PostgreSQL：62 项优先级、双向同意、原生停止证明、重排、新 attempt/fence、取消竞争、成功竞争、老化保护、管理员授权与硬预算检查通过；原生命周期 48 项回归通过。
- Rust 单元及路由测试：103 通过、1 项原有忽略；前端 23 项通过，类型检查及生产构建通过。
- 执行端回归：V-Voice 176、Image Studio 94、Desensitize 60 项通过；V-Sub 私有 broker、参数传递、生命周期及发现回归通过。
- 192 使用原共享目录下载 SD-Turbo 权重；Q4/2 GiB VRAM 设置下两次真实 512×512 PNG 生成通过，cgroup 峰值 2471 MiB，批准内存预算 3072 MiB。此测量采用维护校准隔离流程，不能代替更新后正常调度的部署验收。
- 232 两次真实 PNG 生成及原生退出通过，cgroup 峰值 5789 MiB、独立显存峰值 3340 MiB，批准预算 8192 MiB 主机内存、6144 MiB 显存。
- HybRAG 的实际工厂超时回归已复现旧 60 秒截止时间并验证可信 V-Scheduler 默认 180 秒；三个相关 Go 包 race 测试通过。正式部署后的首次冷调用仍须单独验证。
- 内置执行循环新增实际 HTTP 交互回归：运行中刷新抢占命令、传递让出原因并报告确认停止；图像执行端验证了延迟原生退出后仍可安全重排。

以上是发布前证据；版本发布、三台测试机升级和真实跨应用验收另行记录。


## 0.0.53 优先级、协作抢占与执行端交付（2026-10-21）

新增 `scheduling.priority`（background / interactive / high）、`preemptible`、`allow_preemption` 和管理员 `force_admission`。等待每 30 秒提升一级，同级按提交顺序；运行中执行仅在双方明确同意且支持停止证明时让出资源。Image Studio 的异步任务确认原生退出后以新 attempt / fence 从头重跑，最多三次；同步请求中断后由调用方重试。取消和已成功完成的竞争不会重复执行。普通应用不能自行提升管理员权限，强制尝试仍保留完整实测预算、硬件容量、节点新鲜度、停止证明及至少 1 GiB 主机内存。

V-Voice、V-Sub、Desensitize 接受并传递 `X-VScheduler-*` 调度请求头，Image Studio 的生成 JSON 接受 `scheduling`；实际许可与任务保留这些意图。应用内指南、`docs/application-integration.md`、OpenAPI 和各执行应用 README 已同步更新。试聊新增优先级及双向抢占开关，管理员可见强制尝试；任务卡和等待队列显示优先级，排布顺序采用同一老化规则。正式地址仍推荐 `v-scheduler`，原兼容别名保留。

### 正式发布

| 应用 | 版本 |
|---|---|
| V-Scheduler | [0.0.53](https://github.com/ictrektech/V-Scheduler/releases/tag/v0.0.53) |
| V-Voice | [0.0.24](https://github.com/ictrektech/V-yovoice/releases/tag/v0.0.24) |
| V-Sub | [0.0.10](https://github.com/ictrektech/V-Sub/releases/tag/v0.0.10) |
| Desensitize | [0.0.51](https://github.com/ictrektech/desensitize/releases/tag/v0.0.51) |
| Image Studio | [0.0.69](https://github.com/ictrektech/image-studio/releases/tag/v0.0.69) |
| HybRAG | [0.1.75](https://github.com/ictrektech/WeKnora/releases/tag/v0.1.75) |

GitHub Release 与 VOS 应用商店发布均通过。V-Scheduler 最终流水线 [39547606491](https://github.com/ictrektech/V-Scheduler/actions/runs/39547606491) 成功；官方包 SHA-256 为 `1fb6d37320ce0136f1bb25bc597411451fe91063e8e537c7df3e1c080fda432e`，与 GitHub 资产摘要一致。核心 AMD / ARM 镜像与四个执行端各六种 profile 的受影响镜像完成推送、飞书列回读和仓库清单核验；HybRAG 两种架构完成发布及隔离 PostgreSQL 全量迁移检查。包结构、模板渲染和资产 SHA-256 分别核对，没有将触发打包当作完成。

### 回归与迁移保护

- Rust 103 项通过、1 项既有忽略；真实 Rust / PostgreSQL 支持的优先级协议 62 项、原生命周期 48 项通过。另有严格旧绑定地址、旧队列任务保留、旧 Command 不新增 false 字段、管理员停用不得被策略升级绕过、凭据轮换等回归。合成协议服务与下述真实原生执行分别记录。
- 前端 24 项通过，类型检查和生产构建通过；执行端回归为 Voice 176、Desensitize 60、Image Studio 96 及 V-Sub 专项测试。
- Image Studio 新策略使用独立执行器 ID，保持原预算和凭据；有已受理任务时不自动退休其执行器。未取得回执的持久待提交任务可随新批准绑定恢复，绑定更新与提交/保存回执串行，已受理任务和原生执行仍阻止重绑。实机 192 / 229 的原待提交任务均恢复同一业务任务、生成实际 PNG 并确认退出，无需重建任务；永久 422 明确失败，删除未受理任务不再创建计算。
- 旧内部执行端的私有自动绑定继续使用其已经验证的兼容 URL；公开接入文档仍推荐正式 `v-scheduler`，没有通过删掉兼容验证或放宽身份检查解决迁移问题。

### 真实业务与资源边界

三机原 profile、公共模型目录和安装参数保留。V-Scheduler 为四个健康容器，九组端口、新旧别名和关于中的四项短镜像版本已核验。

- 三机四个执行应用登记与独立节点/应用心跳、批准预算核验通过。Voice / Desensitize 的实际请求携带 interactive / preemptible，停止意图期间保持预约，原生退出和卸载确认后释放；随后实际语音和脱敏调用成功。V-Sub 验证直连、网关、超预算拒绝、设置失配拒绝及恢复、原生取消、调度停止、worker generation 恢复和调度意图透传。
- 三机语音网关 TTS / ASR、OCR、V-ChatCut 普通和流式回答取得实际输出；每次计算仅一份许可，驻留复用与空闲卸载后释放均验证。
- 229 / 232 图像正常生成、低优先级原生任务让出、高优先级运行、低优先级新 attempt / fence 重跑及管理员强制尝试均生成有效 512×512 PNG。旧原生进程确认退出早于高优先级开始，低优先级恰好两次 attempt，结束无 active / suspect 许可。
- 192 在原共享目录补齐 SD-Turbo 选中文件，L4T 默认 Q4 / 2 GiB VRAM 对应实测峰值 2471 MiB、批准预算 3072 MiB；232 实测峰值 5789 MiB 主机内存 / 3340 MiB 独立显存，批准预算 8192 / 6144 MiB。192 更新后的原待提交任务已生成 PNG；后续正向抢占测试在实际可用约 3.3–3.7 GiB 时保持 WAIT_OBSERVED_PRESSURE，因为批准预算加 1 GiB 预留需要 4 GiB。本轮只取消自身排队测试，未降低预算或安全保留；获用户确认后，连续三次无活动推理连接才经 VOS 重启旧独立 ML Server，版本、目录和配置保留，健康检查通过；该旧包写死了七组预热模型，重启后再次占用约 3 GiB 统一显存。192 空闲窗口的正常 PNG 通过，随后的抢占 / 强制放行正向链路仍受真实余量限制，未计作通过；保留排队保护并清理本轮所有排队任务和输出。持久回收该服务权重需要其自身增加按需加载 / 卸载与调度适配，不能通过重启整个 VOS 或降低预算替代。
- 192 已通过版本化管理 API 将统一内存预留明确设为 1024 MiB，保留原容量与常驻基线；未配置节点继续采用自动余量。
- 232 经模型管理 API 卸载重排权重，确认原生 12436 和网关 12537 的 `/api/ps` 均为空后，第一次真实 HybRAG 重排调用在 60.67 秒成功，单份许可释放；没有先预热或用重试掩盖旧 60 秒超时。229 / 232 的 QA、1024 维向量和重排均通过。
- 229 / 232 完整文档 RAG 各产生六份许可且全部释放，上传、解析、检索及回答中的合成事实均通过；192 使用原独立轻量模型完成同一文档流程，两份许可释放，未宣称标准大模型在该机资源不足时通过。测试知识库、会话和轻量测试 Agent 均清理。

0.0.53 的最终修正仅涉及管理员控件显示、类型声明与说明；安装后的 Rust 后端 SHA-256 已与实际原生验收版本逐架构核对一致。三机执行端八项已安装源码摘要均与交付源码一致。

最终 0.0.53 三机各完成 38 次严格稳定性采样：192 为 302.43 秒 / 17 个容器、229 为 303.16 秒 / 18 个容器、232 为 308.20 秒 / 17 个容器。七项已安装应用版本及原 profile / 公共目录核对一致，四个执行应用心跳持续推进，节点采样新鲜，容器健康，无重启 / OOM，结束时无活动或 suspect 许可。采样从网关和四个绑定就绪后开始；升级启动阶段的短暂未就绪不作为稳定运行通过。

最终安装界面通过已有 Playwright / Chromium SDK 实测（Browser 插件未提供）：简中 / 英文 / 繁中、1440×1080 与 390×844，页面身份、有效内容、刷新、全局关于 0.0.53、四项短镜像版本、正式 / 兼容地址和统一指南正常。试聊可选择 high，切换 preemptible / allow_preemption，已验证 VOS 管理员可见并可勾选强制尝试；该显示依据调度管理鉴权，不误用网关 Key 的管理身份。没有通过修改网关资源可见权限来显示控件。页面无框架错误覆盖或相关运行错误；直接内部访问的 favicon 404 单独记录为非阻断静态告警。

详细配置、身份、停止证明和日志只保存在维护端私有构建目录，不提交源码。

## 2026-10-22 内置模型预算校准：发布前验证

- Rust 114 项通过、1 项既有忽略；前端类型检查和生产构建通过。“模型”页显示自动估算、人工校准或直接放行及当前预算，保存人工预算前提示将覆盖自动估算，并支持恢复默认预算。
- tc229 隔离环境（独立 PostgreSQL 18、内部 Docker 网络、内置网关进程与三类 Ollama 协议 fixture）验证：9 个内置绑定均返回自动预算；人工校准后绑定使用校准执行器，数据库执行器定义和许可记录采用请求的 CPU/内存，默认运行上限生效，超出上下文的请求在取得许可前返回 422；direct 后绑定不再包含执行器和上限，网关请求返回 200 且不新增许可；direct 可再次校准，也可恢复自动预算，恢复后重新按自动估算取得许可；非法预算和普通用户访问分别返回 422 / 403。
- 该隔离环境使用协议 fixture 验证网关与控制器路径，不是真实模型输出；真实内置 Ollama 的 QA、Embedding 和 Rerank 调度已在 tc229 另行验证。本功能尚未部署到 192.168.1.35 等正式设备，不替代安装后的真实设备验收。

## 2026-10-22 驻留复用、单模型放行与编辑密钥回归

- ARM Rust 128 项通过、AMD Rust 127 项通过，各 1 项既有忽略；前端 25 项、类型检查、生产构建、16 项打包辅助测试及版本脚本检查通过。单模型放行覆盖 `v-scheduler/ollama-qa/qwen3.5:2b`、上游和原生模型名同时含 `/`、取消放行及管理员权限。
- `SCHEDULER_TEST_RESIDENCY_ONLY=1 python3 scripts/e2e-inference-management.py` 在 192 的隔离 PostgreSQL / 原生协议 fixture 中通过 6 项检查：可用内存 2560 MiB 时连续 27 次普通 / SSE 调用保持同一许可，不增加加载和卸载；可用内存 2047 MiB 时返回 429，原生计算次数不增加。保留默认 2048 MiB 安全余量。
- 232 的隔离真实 Ollama 使用已有只读权重，CPU 执行 `qwen3.5:2b`。一次冷调用后再连续调用 27 次，28 次均保持同一许可及同一 `llama-server` PID，无中途卸载重载。自动预算 6254 MiB，原生报告驻留约 2226 MiB；后续心跳注入 6588 MiB 可用内存，覆盖预算差额与 2048 MiB 安全余量，但低于旧算法要求的 8302 MiB。这是受控遥测压力测试，不代表该主机实际仅剩这些内存。证据及复现脚本在 `~/dev/build/V-Scheduler/resident-real-20261022/a9b5a0ad7fb74bd6bddba152ede47482/result.json` 与 `~/dev/build/V-Scheduler/real-residency.py`。未修改已安装服务、模型或用户数据；隔离容器与网络均清理。
- 资源单测覆盖截图的 6144 MiB 预算 / 5589 MiB 可用内存、仅抵扣已观察驻留占用、未分配运行预算、其他预约、独立显存、统一内存、缺失或异常原生数据，以及不可突破的安全余量。
- 编辑上游的真实 HTTP 回归要求服务端携带原密钥才能取得模型列表；空白输入可测试并保存，响应不回显密钥，持久文件可重新读取原值。其他用户不能借用密钥；地址或协议变化后不能静默将原密钥用于探测。
- 完整 `e2e-inference-management.py` 的重启后模型预热步骤仍失败；使用未修改的 0.0.67 ARM 镜像和原始脚本复测，同一步骤也失败。本次专项检查通过，未将完整管理流程计作通过；该既有重启预热问题不在本轮三个修复范围内。


## V-Voice 0.0.27 接入与瘦身运行时校准（2026-10-22）

- 固定 Thor 候选镜像 `sha256:f1bfbfe4c81cc0d6d1bb48e892a0f541eadd6b79ec38b9509ebb443d3f7c69cf`，不复制生产绑定、不并行注册生产生命周期身份。每次隔离原生测量使用独立受限身份、真实许可与 execution claim，确认原生及容器退出后释放，再禁用临时执行器并撤销身份；共享权重只读。
- 原生小模型两次独立运行，每次两轮：Kokoro 512 字符、SenseVoice 20 秒、CAM++ 组合调用；cgroup 峰值 1610 MiB，统一内存池的宿主可用内存最大下降 2580 MiB。在 4 GiB 容器限制和 CPU 4500m 限制内完成，原 4 GiB 审批不变；另验证 ASR 原生模型加载后的运行中停止。
- Whisper Tiny、Qwen3-ASR 与原生语音/声纹组合两轮完成；cgroup 峰值 3004 MiB，宿主可用内存下降 5377 MiB。较大模型保留原审批预算，不借用小模型结果。
- VoxCPM2 Q8 使用合成参考音频生成有效 WAV，并在下一次生成未完成时停止；Kokoro Q8 生成有效 WAV。实际映射加载 CUDA 13、cuBLAS、NCCL 和宿主驱动库，CUDA 后端初始化真实 NVIDIA Thor。GGUF cgroup 峰值 2361 MiB、宿主可用内存下降 7854 MiB，沿用现有预算。该项为隔离原生二进制验证，不替代正式安装后应用 API 的绑定/生命周期验收。
- 原始记录在测试机 `~/dev/build/V-Scheduler/voice27-20261022/calibration/`，审批清单记录对应 evidence ID 与镜像 ID。地址回归保持 0.0.27 使用正式 `v-scheduler` 地址；退役回归验证四个 PyTorch 原生模型从新版绑定、网关策略及执行设置移除，身份保留、revision 前进。

- 192 固定 L4T 镜像 `sha256:0505ff91a032b40e78ba4665c436683d670f6f63f385c1046a9e26f8f5239d49`，沿用 `kokoro-multilang,paraformer-zh,sensevoice-int8` CPU 覆盖，仅批准原来的 Kokoro/SenseVoice。两次独立运行各三轮，12 次原生工厂调用均确认 CPU；1.5 GiB 内存/swap 硬限制内完成，cgroup 最大 1518 MiB，模型阶段可用内存下降最大 876 MiB，稳定复测整机下降 1166 MiB，无观测到的进程 GPU 分配。首轮全机启动下降 1898 MiB 与构建收尾/容器创建重叠，单独保留原始记录，不全部归因于模型请求；每轮卸载回到约 80 MiB RSS。原 1792 MiB、CPU 4500m、GPU 0 审批不变。证据 `voice-tc192-25a6ffcdc6e34b05bb462332ef2f7d99`、`voice-tc192-7b2b64d6f5524390b09f1a129e7700b3`，真实许可认领、原生退出与释放均通过。

## V-Voice 0.0.28 最小版本兼容（2026-10-22）

AMD Rust 127 项、ARM Rust 129 项通过，各 1 项既有忽略。版本升级回归比较 0.0.27 与 0.0.28 的完整绑定、执行器、凭据、revision 与网关策略保持相同，涵盖 Thor 原生小模型与退役限制、Orin CPU 1792 MiB 原预算。审批清单去掉新增版本键后与前版完全一致，无新增模型、硬件或预算审批；沿用已有强身份与 execution claim 核验。此次不涉及前端或 V-Voice 代码。

0.0.70 已发布 GitHub 安装包 `v_scheduler_0.0.70_pull.tar`，Actions 39795883740 的 App Store 发布步骤成功；229 通过 VOS 正式升级完成，保留 `thor-spark` profile 与公共目录。实际运行 ARM manifest 为 `sha256:80f01901f669bce17e86d38bcf6bef28c4ded509f6a5376e326ae07b44f9c448`，确认内置 0.0.28 审批记录。升级前后现有 Voice 0.0.27 的 7 个模型映射、执行器资源、身份摘要与 revision 30 完全相同，4 个退役映射及网关策略仍为空；心跳新鲜，活动/suspect 许可、集成任务、未完成作业和工作台活动均为 0。这是 Scheduler 配套就绪验证，Voice 0.0.28 正式升级后的业务验收由其发布任务继续完成。

## 多模型共享驻留与请求优先级（2026-10-23）

- 发布前隔离回归：真实 Rust Controller、PostgreSQL 和受控原生协议服务通过 53 项检查。覆盖 QA/Embedding 交替及 HTTP/SSE、同模型并发不重复预约权重、跨模型等待计算资源、不因切换模型无条件卸载；交换模型的 high/background 请求优先级后，两轮均按请求优先级执行。
- 反例：相同多模型场景在未修改的 0.0.70 二进制上因单模型驻留淘汰而失败。新增迁移修复等待表只接受 0/1、却由接口接受 high=2 的约束冲突；增量构建显式跟踪迁移目录，防止新迁移漏进测试二进制。
- 安全回归覆盖实时内存底线拒绝、第三方不能停放内置许可、原生仍计算时不能返还计算预算、停放凭据不能直接启动计算。AMD64 Rust 128 项通过、ARM64 Rust 130 项通过，均各有 1 项既有忽略；前端 25 项、类型检查及生产构建通过。
- 207 L4T 冷加载校准：QA 8192 context/256 输出、Embedding 16 条长输入、Rerank 16 条长文档的整机可用内存最大下降分别约 2779/1405/1116 MiB。校准只用于该机具体模型与参数，不作为其他模型或节点的统一预算。发布与目标机器完整业务验收另记，以上隔离测试不代表已升级。

- 原有完整管理回归 47 项通过：排队/取消/老化、已批准抢占与强制请求、原生任务、停止证明、故障恢复、控制器重启、模型启动/停止及权重更新/删除均通过。重启测试改为等待 Controller 健康检查完成，避免将已加载网关页面误当作调度控制器就绪；诊断日志同时保留标准错误输出。

### 207 L4T 实机验收及输出限制修复

- 0.0.71 通过 VOS 官方应用升级完成，沿用 L4T profile 和共享模型目录。仅该机校准 QA/Embedding/Rerank 为 3584/1792/1536 MiB，系统内存预留 1024 MiB、空闲保留 300 秒，三个模型均关闭直通放行。QA 使用 8192 上下文、128 批量、4 线程；输出批准上限 8192，以匹配 HybRAG 当前 8000 token 的调用配置。
- 11 次真实组件调用（含同模型并发）均成功；跨模型交替后仍为三份原许可、相同原生进程，最低可用内存 4298 MiB。完整 HybRAG 上传、解析与摘要、向量/关键词检索、重排、RAG 回答两轮通过；第二轮不新增许可，三个模型保持驻留，结束后无 suspect 和原生在途计算。只创建并删除自有合成知识库与会话。
- 实机两轮将 Embedding/Rerank 的 high/background 优先级交换：先排队的后台请求均等待后到高优先级请求先执行，证明优先级随任务而非模型固定。
- 实测另外捕获既有校准参数问题：省略原生 `options.num_predict` 时较小 `max_tokens` 被批准上限覆盖。修复后补入请求 8 token 的回归断言，AMD64 128 项、ARM64 130 项再次通过，各 1 项既有忽略。该修复补发至后续版本并重新升级验证，不能将 0.0.71 镜像视为已包含。

### 0.0.72 发布与 207 最终验收

- [发布工作流](https://github.com/ictrektech/V-Scheduler/actions/runs/39887425901) 的 Release 与 App Store 作业均成功；[0.0.72 安装包](https://github.com/ictrektech/V-Scheduler/releases/tag/v0.0.72) SHA-256 为 `a65f2c8aaf3f1b736debfce7a8b9da36d1d889d38b9219dc96d5b472f2b5bd1f`。两种架构镜像均发布并写入飞书；ARM64 digest `8fe77ea137dbdcd8ecf9369e3989f54ecebfa8de327f89299392cf77d98014b0`，AMD64 digest `30030e2c3fa3b99095f7e6643d2771df16c412733ed95014b7017edc66c57cbe`。
- 207 通过 VOS 官方应用升级完成 0.0.72，运行镜像 digest 与上述 ARM64 一致；原 L4T profile、安装参数和公共模型目录保持。上述三模型校准、1 GiB 系统预留、300 秒驻留策略均在升级后保留。
- 在最终安装版本重跑：11 次真实组件调用全部成功；同模型并发与跨模型切换仍复用三份许可、相同原生进程，最低可用内存 4090 MiB。完整 HybRAG 文件上传、解析与摘要、检索重排、流式 RAG 回答全部成功；该业务链路不新建许可，直接复用三份驻留，结束可用内存 4065 MiB。
- 最终版本再次通过两轮实机 high/background 请求交换测试；较晚到达的高优先级任务均先于已排队后台任务完成。申请 `max_tokens:8` 的真实 QA 请求最终输出恰为 8 token，没有被扩为模型默认上限。结束后保留三个空闲模型、原生计算槽为零、suspect 为零；所有自有测试知识库/会话已删除。
- 实机证据位于测试机 `~/dev/build/V-Scheduler/hybrag-207-20261023/` 下的 `managed72.log`、`rag72.log`、`priority72.log`、`final-installed.json`。本轮业务验收针对 207 HybRAG 与内置三后端；不声称其他应用已逐一完成真实业务重测。

## Provider、模型工作台、心跳与认证恢复（2026-10-27）

本轮保留原协议、权限、资源准入、host alias、端口、profile 和共享目录约定。模型与上游统一按来源展开；权重管理、试聊、模型元数据/能力/接口、放行、路由与预算设置仍可访问，旧页面 hash 仍兼容。

- 229 同步本地源码后执行 Rust 全量测试：156 通过、0 失败、0 忽略。包括隔离 PostgreSQL 17 的恢复与身份围栏、真实 Ollama 只读能力发现、真实 Rust 网关经原生 SDK 访问隔离 HTTP 服务；Chat Completions、Responses、Messages 均覆盖流式与非流式。临时数据库使用独立容器及 tmpfs，不连接正式数据库。
- Provider Node 测试 14 项通过：OpenAI、Responses、Anthropic、Gemini、Bedrock 签名与错误、OAuth 刷新持久化/复用、工具调用、取消和重复 Qwen catalog 合并。42 个 dsh provider ID 由 48 个去重配置预设覆盖；测试使用真实锁定 SDK 与隔离协议/凭据服务，不代表已验证所有供应商付费账户的权限与额度。
- 前端 39 项通过，Vue/TypeScript 检查及 Vite 生产构建通过；保留既有大 chunk 提示。覆盖来源分组、空来源、能力的中英繁体搜索、认证/供应商错误边界、安全诊断缓存和刷新令牌恢复。
- 由实际 Dockerfile 提取的 Debian/Node/SDK 运行层构建与无网络 catalog smoke 通过，确认 Node 依赖及 LICENSE 齐全；这是运行层验证，不等同于完整 VOS 镜像发布或安装包验收。
- 编译后的实际界面验证：概览配置入口、来源/应用分组、带引号名称编辑、单模型保存仅提交选中 ID、原生 Provider 凭据设置、模型设置刷新后保留、桌面及 390px 窄屏、中英繁体切换、统一 API/应用接入指南。未修改正式应用配置。
- 编译界面注入过期平台 JWT 和失败的 authorize/confirm，随后模拟平台 token 轮换：模型页面自动恢复，无原始错误横幅，浏览器控制台无 error。高级管理 → 诊断日志显示 VOS_JWT_EXPIRED 与 VOS_AUTH_REFRESHED，仅记录安全错误码、阶段、时间及次数，无 token、密钥、原始响应；支持复制和清空。单元测试另覆盖空闲 refresh_token 续期、并发合并、退出/用户切换围栏及供应商 401 不触发浏览器登录恢复。
- 注册服务心跳超时/不可用时移出上游目录，带完整快照的心跳可自动恢复；静态手动上游不因旧到期字段消失。移出目录不释放仍在执行的资源许可，原停止证明与私有服务归属围栏保持。

测试日志位于构建机 `~/dev/build/V-Scheduler/provider-ui-20261027/` 的 `backend-all-test.log`、`native-test.log`、`ui-test.log`、`ui-build.log` 与 `docker-runtime.log`。本轮未发布新版本，也未更改测试机已安装的 VOS 应用版本。

## 0.0.79 发布、三机升级与双语文档验收（2026-10-27）

- 原生 Provider/界面整合先发布 0.0.77；实机发现相同完整模型名的来源设置被管理列表去重，0.0.78 修复管理展示并补齐视频结构化来源名称翻译。不同前缀一直不会合并，推理 `/v1/models` 的去重和路由保留。0.0.79 进一步补齐共享界面默认选项、日志表头等翻译，并新增静态 Vue 文案缺失检查。
- 最终源码后端全量 157 项通过（含隔离 PostgreSQL、真实 Ollama 元数据、原生 SDK 网关转换三项可选测试，0 忽略）；前端 41 项及类型检查/生产构建通过。Provider 运行时既有 14 项验证保持，后续补丁未修改该运行时。
- 0.0.79 [GitHub Actions](https://github.com/ictrektech/V-Scheduler/actions/runs/40442445614) 的 release、appstore 作业成功。安装包 `v_scheduler_0.0.79_pull.tar` SHA-256 为 `661d82093e6f791938b7f89e83f962444abbffd976e7d3e29f1e486f93e352b1`，外层仅 `app.tar.gz`，内层版本、全部 profile 和具体镜像已核对。
- 两种架构最终镜像均发布并在飞书回读确认：ARM `arm_20261027` digest `ea4e72116c1bac65f816484f1470ff874a167ec248e2a117c1c76d4089888148`；AMD `amd_20261027` digest `61db4c84067f211c71785eb7578ff7d7d5ab97138341b2c5ccc81a8e0e762caa`。
- 192（l4t）、229（thor-spark）、232（amd）均通过 VOS 官方应用升级完成 0.0.79；将最终安装配置与升级前基线逐项比较完全一致，公共目录 UUID、实际 /data 挂载源和原 profile 保持。实际容器镜像与对应 registry digest 一致，关于页版本正确。
- 每机均通过真实 DeepSeek 原生目录探测、仅选一个模型保存、流式/非流式轻量调用及原透明协议探测。测试调用固定到专用测试上游并使用原生模型 ID；不向其他现有上游分流。验证完成删除测试来源与临时密钥，不改变用户原有连接。
- 每机均实际验证 healthy=false 后目录立即移除、完整快照心跳恢复、30 秒心跳中断后目录自动移除、再次完整心跳恢复；静态配置保持。未加载模型或借目录下线释放执行许可。
- 每机以已安装的前端 bundle 和真实 VOS OAuth 端点执行浏览器续期验证：只在隔离测试 iframe 将授权码响应的客户端缓存期限缩短为 1 秒，随后产生真实 refresh_token 请求并自动恢复。未修改宿主时间、平台 token 寿命或正常用户会话；页面保留内容，日志仅显示安全事件。正式 VOS 页面另行确认新版加载、登录连接、模型来源与英文名称完整显示。该方法为加速客户端过期分支测试，不声称等待了平台 token 的自然寿命。
- 中英文 VAI 使用指南原位更新 V-Scheduler 章节，替换原各 10 张截图，另各增 Provider/诊断日志 2 张，全部来自 0.0.79 已安装界面。截图中配置表单未保存，也未触发下载/计算；所有原文块保留，图片 token 和新增章节完成回读核对。其他应用的版本基线未冒称本轮重新验证。

本轮完整证据在 `~/dev/build/V-Scheduler/provider-release-20261027/`：各机 `verification.json`、`auth-browser-evidence.json`、`live-test.log`，本机包验证、CI 日志与 `feishu/` 更新日志、双语截图。真实付费账户接入验收针对 DeepSeek；其他 Provider 的协议/签名/OAuth 路径使用隔离测试，不宣称所有供应商账号均已实测。


## V-Voice 新版本绑定地址回归（2026-10-27，0.0.80）

根因是按枚举版本选择调度地址，新版 0.0.30 落入旧 `v-router` 分支。207 的真实现场为 V-Voice 0.0.30 / L4T、Scheduler 0.0.77；Voice 已接受 revision 2，待下发 revision 3 使用错误旧地址并被返回 422。

- 红绿回归：未修复代码在 0.0.30 上失败；修复后 0.0.30、0.0.31、0.1.0、1.0.0 保持正式 `v-scheduler` 地址、身份、模型与资源映射。显式版本校准限制仍拒绝未批准版本，错误版本仍拒绝。ARM 后端完整 159 项通过，包含隔离 PostgreSQL 和真实 Ollama 元数据测试，0 忽略；本次未修改前端。
- 正式发布：Actions 40445641209 的 release/appstore 均成功；安装包 SHA-256 `0868032c7f4bfe5e0f2eb71341a6d2f053c1103070d7ec5e8f2b8acc76898f61`，包结构、版本与占位符检查通过。ARM 镜像 digest `cff9a881e700ca60419a19eb832996ebefa31283358781098ebc8610960b8199`，AMD digest `85609415b3ac04fac7e3fce23684fcbcb967e76a7deb310cb54b0abcaad75551`。
- 192 / 207 / 229 / 232 均通过 VOS 正式升级至 0.0.80，依次保留 l4t / l4t / thor-spark / amd profile 与公共模型目录；安装运行镜像 digest 与发布值逐机一致。V-Voice 未重装、未降级，207 保持 0.0.30，其余保持当时安装的 0.0.29。
- 四机各完成 SenseVoice 直连 API 和统一网关 ASR，共 8 次真实请求，均 HTTP 200 且识别合成短句关键词正确；观察到实际调度许可，测试后卸载本次加载模型并确认许可释放。207 自动接受正式地址 revision 4；错误旧地址仍返回 422 且不改变已接受 revision。
- 192 / 229 / 232 的 Image Studio、脱敏、V-Sub 均完成当前完整绑定的原 revision 幂等 POST 回验，未更换应用身份或手改令牌；232 的 V-YuE2 同项通过。229 的 V-YuE2 没有获批模型和有效绑定，未把它冒称为业务调用通过；本轮不新增模型审批。其他应用现有兼容地址继续保留，这些绑定回验不等同重新测试它们所有业务功能。

原始证据：测试机 `~/dev/build/V-Scheduler/voice-binding-20261027/` 下的 `verification.json`、`after80.log` 和完整测试日志；VOS 升级任务及目录对比保存在 `provider-release-20261027/app-upgrades/`。


## 跨应用实际调度调用与升级恢复（2026-10-27，0.0.81）

### 控制面与正式安装

0.0.81 的 [发布工作流](https://github.com/ictrektech/V-Scheduler/actions/runs/40453488945) Release / App Store 作业成功，安装包 SHA-256 为 `c95d2b196d8a05d8455081e87a0ad99afff9f561dcf4a58e2f9fe0f7c44e8eb4`。ARM / AMD 镜像 digest 分别为 `79b939a0813ab4493408053e3002c59f3c9670f4469c84212197a26bb8ffb9ca` / `3cd0928a501c3ec673113586f6162a2f3c731a4d1880b1a408e1632437b6310a`，已推送并写入飞书。

192、207、229、232 均经 VOS 正式升级至 0.0.81，分别保持 l4t、l4t、thor-spark、amd profile 与共享目录。207 使用原 V-Voice 0.0.30，其余三机使用 0.0.29，四机直连与统一网关的 SenseVoice 实际识别均成功，并核验许可、原生卸载和释放。

绑定确认现在要求 HTTP 成功、`configured: true` 和完全匹配的正整数 `binding_revision`，支持裸 JSON 与 `data` 包装。旧 HTTP 200-only 逻辑在未配置/陈旧 revision 的红例上失败；修复后拒绝假 ACK 并保持后续重试。未来版本元数据不能改变已有身份、模型、资源映射；改变执行配置仍必须重新批准。完整 Rust 161 项通过、0 忽略（含隔离 PostgreSQL 与真实 Ollama 元数据），前端 41 项、类型检查和生产构建通过。

### 192 / 229 / 232 实际业务矩阵

以下调用关闭目标 Ollama 模型直通；验证实际输出，同时记录 permit 或异步任务/预约，结束后清理自有合成数据并恢复放行设置。应用自身各自的 profile 保持，不以 Scheduler profile 替代。

| 应用 | 已安装版本 | 192 | 229 | 232 | 实际验证内容 |
| --- | --- | --- | --- | --- | --- |
| V-Voice | 0.0.29 | 通过 | 通过 | 通过 | SenseVoice，直连和统一网关，实际文本、许可与卸载释放 |
| Desensitize | 0.0.53 | 通过 | 通过 | 通过 | 文本 NER 与合成图片 OCR/脱敏，实际结果和原生许可 |
| Image Studio | 0.0.76 | 通过 | 通过 | 通过 | SD-Turbo 512×512、4 steps，下载真实 PNG，调度任务完成与预约释放 |
| HybRAG | 192/229: 0.1.75；232: 0.1.76 | 通过，两轮 | 通过 | 通过 | 上传自有文档、解析/摘要、向量检索与重排、流式回答准确返回文档中特有事实 |
| ChatCut | 0.0.30 | 通过 | 通过 | 通过 | 普通请求及 SSE 非空内容，复用驻留预算，空闲卸载释放 |
| Harness | 192/229: 0.1.11；232: 0.1.12 | 通过 | 通过 | 通过 | VOS 用户代理、模型发现、普通及 SSE 非空内容；无效凭据 401、越权管理 403 |
| V-Sub | 0.0.15 | 通过，保留 auto | 通过，保留 gpu-only | 通过，保留 cpu-only | 原设置下直连/网关 ASR、输入及参数拒绝、业务取消、调度停止与原生退出证明、worker generation 恢复后再次识别 |
| V-YuE2 | 229/232: 0.0.5 | 未安装 | 后续 0.0.82 补齐并通过，见下文 | 通过，两轮 | 原生 10 秒音乐生成、有效非静音浮点 WAV、生成后立即读取音频、许可与原生进程退出 |

192 的完整 HybRAG 流程在其他构建进程退出后连续两轮通过，最低可用内存约 2100 / 2303 MiB；未降低 1 GiB 系统预留或更改原 ML Server 预加载设置。临时 QA 使用现有 qwen3.5:0.8b CPU 路径，其余组件沿用既有模型；用户默认模型不变，临时模型配置、测试知识库及会话已删除。这不是对所有模型、所有并发负载的性能保证。

V-YuE2 0.0.5 [发布工作流](https://github.com/ictrektech/v-YuE2/actions/runs/40456293037) 成功，包 SHA-256 `43538d99d80b4d38967f5bac093b4a4af4127195ff7cd103e3fe96812f748fa6`。229 / 232 按原 profile 和目录正式升级，六个 profile 复用原已发布原生运行时，仅替换网关；安装镜像及 Go 二进制已核验。修复生成结束时 worker 退出造成的读音频 502：仅 bodyless GET/HEAD 在确认旧 worker 已退出后重试一次，取消和超时受控，POST/生成不重放。Go 回归和 race 检查通过。

### V-Sub 原配置复核发现的问题

原 0.0.14 的 CPU 受控执行生命周期测试通过，但恢复用户设置后，192 `auto`、229 `gpu-only` 会选择未经批准的 GPU addon 而返回 422；232 `cpu-only` 可正常调用。不能把临时 CPU 设置下的成功视为原配置验收。

修复在加载 addon 前通过已认证的私有 broker 读取当前模型与 worker generation 对应的校准运行配置，不返回调度凭据、不申请资源。保留桌面加速偏好，任务展示实际后端；不放宽 VAD、输入范围、共享权重路径、预算或停止确认。39 项 Node 私有 broker / 客户端 / 生命周期回归通过，包含跨用户、陈旧 generation、错误 addon/后端/参数拒绝及不分配许可的运行计划查询。[0.0.15 正式发布](https://github.com/ictrektech/V-Sub/actions/runs/40462267148) 的 GitHub Release 和 App Store 步骤均成功，包 SHA-256 `62359bed7150a617e3a760a7d4035a009c740fb770def509f8c1c67f348dad8d`；依赖解析为当时最新已发布 Scheduler 0.0.81，六 profile 镜像全部发布并写入飞书，原生运行时层及 CPU addon 哈希保持。三机按原 l4t / thor / amd-cuda profile、公共目录正式升级后，原 auto / gpu-only / cpu-only 偏好保持，全部完成上述实际生命周期测试和额外一次非空 ASR。192 / 232 首次升级探测遇到正常 generation 重绑等待，测试修复重复读取 HTTP 错误体后重跑通过；未跳过 generation 检验。既有共享权重测试补齐汇总标签后，crash 类型检查与四项权重路径隔离测试通过。取消测试区分“申请前已取消”和“已提交申请后取消”：前者不发申请，后者确认不启动原生计算并释放返回的许可；原生调度四项专项测试通过。

原始证据保存在各测试机 `~/dev/build/V-Scheduler/business-20261027/client-tests/`，包括 `business-results.json`、独立功能结果、调度采样、恢复与清理审计；本地脱敏汇总位于 `~/dev/build/V-Scheduler/business-20261027/{192,229,232}/`。历史失败记录保留，以最新对应版本及原配置复测为准。

最终三机审计：原模型放行设置已恢复，原生计算槽为零、队列为空、suspect 为零，四个原生执行应用心跳新鲜，无活动应用执行，测试驻留许可已全部释放。232 最终检测到 Harness 0.1.12，已补跑该正式安装版本的普通与非空 SSE 调用及权限隔离，结果通过。

V-Sub 后续完整 [CI 40463130778](https://github.com/ictrektech/V-Sub/actions/runs/40463130778) 成功，覆盖 i18n、四组 TypeScript 类型检查、全部配置/字幕/引擎/崩溃等测试以及 renderer + main 编译；远端完整崩溃回归 23 个套件通过。测试修正仅涉及既有断言和汇总标签，不改变 0.0.15 已发布运行时代码。


## 229 Thor / v-YuE2 Q8 校准补齐（2026-10-27）

原 229 安装的是 Q5 组合；本轮通过正式应用的共享模型下载流程补齐 Q8，保留已有 Q5 和其他权重。实测组合为 Q8 backbone、F32 VAE、companion v9，固定发布原生引擎 SHA-256 `9195b5bcd5f1cce873ea9730dc08c281a167a1a01393f85d4b7e45cf9f46052d`，硬件为 NVIDIA Thor / aarch64 / unified，VOS profile 为 `thor-spark`。既有模型许可确认沿用，不代用户作新确认。

隔离校准仍由正式 Controller 准入，使用独立执行器、服务身份与数据目录，原生镜像与正式 0.0.5 相同。4 CPU / 12 GiB 校准上限没有触发 CPU throttling 或 OOM；没有扩大原节点 4.5 vCPU / 20 GiB 预算。CUDA0 自检、10 秒 8 步生成和 120 秒 32 步、1024 prompt / 4096 lyric Unicode 字符、64 KiB 请求均通过；输出为非静音、有限样本的 float WAV，时长约 9.9987 / 119.9987 秒。排队占用期间不启动原生引擎，应用取消与 Scheduler stop nonce 均等待进程退出、卸载后释放许可。

200 ms 采样得到 cgroup 峰值约 1084 MiB、整机 MemAvailable 最大下降 6485 MiB，两者保守相加为 7569 MiB（可能重叠），CPU 峰值约 1351 millicores。批准预算为 2000 millicores、10240 MiB 统一内存；`gpu_memory_mib: 0`，不再独立重复计入同一 GPU 统一内存。只覆盖该实测模型/引擎/参数和上述边界。

新增 ARM 回归在补入审批前为红例，补入后 10 项应用绑定测试通过，覆盖实际架构/profile/hardware/runtime 匹配、统一内存不重复预算、版本变化保留绑定、未测参数和硬件不匹配拒绝。测量与私有原始证据位于229 `~/dev/build/v-YuE2/calibration-229-20261027/`；正式安装验收已完成：

- [0.0.82 发布工作流](https://github.com/ictrektech/V-Scheduler/actions/runs/40467626219) 的 Release / App Store 均成功；包 SHA-256 `e7ac69fd6af8d4fc73a2352a59c337b404eddcfe4b2556ee44fce274a23a6c2f`。ARM / AMD 镜像 digest 为 `89664b545c82e100fcb732c26db423b06be91c56e3e141de9e7d0dd8bf64df61` / `d85b2dd275e6294b57bf9fcdccfa44fe6c9e9adcedbe6b68390f7fb8ea0da409`，均已发布并回读飞书；ARM、AMD 应用绑定回归各 10 项通过。
- 229 经 VOS 正式升级至 Scheduler 0.0.82，保留 `thor-spark`、公共目录和节点原预算/基线。v-YuE2 保持 0.0.5。校验安装镜像及其内置 Thor 审批后删除本轮临时 `/config/app-approvals.json`，后续测试完全使用发行版内置校准。三份共享权重均逐文件核对 pinned SHA-256。
- 正式应用经 V-Scheduler 实际生成两次：10 秒约耗时 10.48 秒，120 秒 / 32 步 / 64 KiB 最大请求约耗时 110.07 秒；得到约 9.9987 / 119.9987 秒的有效非静音 float WAV，样本全部有限，音频读取成功。观察到真实调度许可，目标直通关闭。自有歌曲、任务和输出均删除。
- 正式容器保留原 8 CPU 上限，最大输入复测观测 CPU 峰值约 1204 millicores，cgroup 峰值约 3205 MiB、整机可用内存下降 4115 MiB，保守合计 7320 MiB，未超出 2 vCPU / 10 GiB 审批，CPU throttling 为零。此项补验正式配额下的实际执行，不依赖隔离容器的 4 CPU 上限。
- 最终自动绑定已接受 revision 4、批准模型数 1，应用心跳新鲜；原生进程与 lease journal 均不存在，无活动计算、排队或 suspect，放行设置恢复。临时校准容器已删除、接入已注销、执行器已禁用、服务身份已吊销，全部 8 份探测许可释放；不保留可调用的校准控制入口。

最终证据：229 `~/dev/build/v-YuE2/calibration-229-20261027/{acceptance-final,builtin-proof,model-proof,cleanup-proof}.json`，以及 `business-20261027/client-tests/{yue2-functional,yue2-max-functional,yue2-max-production-measurement,final-audit}.json`。


## Models.dev 目录与保留 pi-ai 调用层（2026-10-28）

采用 Models.dev 元数据目录、原有 pi-ai 1.1.0 调用层及既有兼容代理。未启用实验 Rust 供应商鉴权实现，未改变已有供应商 ID、SDK URL 默认值、私有凭据边界、OAuth 刷新或订阅登录流程。目录内 230 家供应商、8787 个模型表示公开元数据覆盖，不代表这些账号、模型均可调用；42 个原生 SDK 供应商仍按现有运行时能力提供。SDK/npm 字段只作数据，不安装或执行远程代码。

229 ARM 后端回归 166 项、232 AMD 后端回归 164 项通过，各有 3 项既有专项测试默认忽略；额外执行原生网关 E2E 通过，覆盖普通及流式协议、身份隔离和私有凭据。SDK 固定协议测试 14 项、前端 41 项及生产构建通过。新增目录管理路由权限、404/405/501 模型发现回退边界、401 不回退、注册元数据补充和显式能力优先均有测试。目录更新失败保留可用元数据，离线使用内置快照。

使用现有获准凭据经保留的 pi-ai 对 DeepSeek 和 MiMo 各进行普通、流式真实调用，四项均返回 HTTP 200 并验证完成内容。其他供应商以共享协议、鉴权及隔离回归为验证范围，不声称逐家完成真实调用；不要求逐家提供密钥。上述为源码验证；正式发布验收见下文，未将发布等同于测试机安装升级。


正式发布验收（2026-10-29）：[0.0.83 工作流](https://github.com/ictrektech/V-Scheduler/actions/runs/40722581623) 的 Release 与 App Store 两项均成功，[正式 Release](https://github.com/ictrektech/V-Scheduler/releases/tag/v0.0.83) 已包含 `v_scheduler_0.0.83_pull.tar`。包 SHA-256 为 `dfa517a9f67ab4af95f2a1ce379c192d341198e60387345d13bd2588d5a42b51`；下载回读确认外层仅含 `app.tar.gz`，内层版本及镜像引用正确。

ARM 镜像 `arm_20261028` digest 为 `d738dcbd752c082f904d037049ca4a6671253fbda95af8fb8310ac406f601bf1`，AMD 镜像 `amd_20261029` digest 为 `fff4a1c6bf10e1a89e545cafdff1874eee8173aa2fa0a1b679dc4da25f4f7ba8`；两者均推送并回读飞书对应列，包内引用一致。发行镜像确认包含 Node 24.22.1、固定 pi-ai 1.1.0 worker、界面与 Models.dev 许可证。APT 构建增加 IPv4、超时和重试边界；AMD 下载受阻时使用临时构建代理取得相同官方校验基础层与签名系统依赖，不改变应用配置。代理、隧道及本地/远端临时镜像传输文件均已清理。本轮完成正式发布，未执行新的测试机应用升级。


## 安装后管理用户与模型 API Key（2026-11-09，0.0.97）

[0.0.97 工作流](https://github.com/ictrektech/V-Scheduler/actions/runs/42577079587) 的 Release 和 App Store 均成功，[发布包](https://github.com/ictrektech/V-Scheduler/releases/tag/v0.0.97) SHA-256 为 `b3648745e72eded9e85903d7d9f4d485f38cac5c1e71db200710361d914dc9be`。下载回读确认外层仅有 `app.tar.gz`，内层为 0.0.97，使用本次发布并写入飞书的 ARM / AMD `*_20261109_keys97` 镜像。原 Ollama 镜像保持复用。

- 229 ARM 通过 181 项后端测试；4 项既有 PostgreSQL 专项默认忽略，本次不涉及数据库协议变更。前端 42 项测试、TypeScript 检查和生产构建通过。新增覆盖 Key 哈希存储与文件权限、VOS 账户停用/删除/角色变更、到期与撤销、管理权限隔离、模型 Key 范围、注册时设置、重注册保留，以及两种协议的普通/流式/指定上游请求。
- 35、229 经 VOS 正式升级至 0.0.97，均保留原 `thor-spark` profile、用户配置和共享模型目录。229 实际容器使用 `v-scheduler:arm_20261109_keys97`，Key 存储权限为 0600。
- 每台通过 34 次临时 HTTP 推理服务的普通与 SSE 成功请求，覆盖 VOS token、个人 Key、模型 Key、OpenAI / Anthropic 和指定上游。另验证 private 的匿名/错误 Key/跨模型拒绝、public 的无 Key/有效 Key/任意 Key、禁止 Key 管理配置或签发其他 Key、模型 Key 自选设置与轮换、撤销后拒绝、重注册不丢失已有 Key，以及 VOS 鉴权继续可用。此项验证网关鉴权与协议链路，使用无模型权重、无数据库连接的临时服务，不作为真实模型或 Agent 工具调用验收。
- 两台临时模型注册已注销，各 4 个测试 Key 均已撤销；临时 HTTP 容器已删除。既有上游、模型权限、Key 和共享权重未修改。
- 229 的中英文实机界面验证顶栏入口、模型行跳转定位、模型 Key 设置表单与应用内 API 文档快速跳转。两份飞书用户指南各新增 27 个内容块和 3 张对应语言截图；9 个快速链接可定位，上传截图逐字节回读一致，原有其他应用章节保持。

脱敏汇总及文档截图位于本机 `~/dev/build/V-Scheduler/api-keys-20261109/`；远端测试/构建日志位于对应机器 `~/dev/build/V-Scheduler/api-keys-*.log`。

## 2026-11-09 · 0.0.98 API documentation audit

- Published [0.0.98](https://github.com/ictrektech/V-Scheduler/releases/tag/v0.0.98); GitHub Actions [42583414585](https://github.com/ictrektech/V-Scheduler/actions/runs/42583414585) completed both release and App Store jobs successfully. The downloaded pull package contains the final ARM/AMD `20261109_docs98` images.
- Matched the shipped route tables against both gateway guides/OpenAPI documents and the controller/weights routers. The complete index covers 214 gateway, 57 controller and 33 weight-management operations. CI now checks route coverage, bilingual request-schema parity and reference-index coverage. Rust regressions compare routing/Auto fields and defaults against their serialized types.
- Completed schemas and examples for registration scheduling (`cloud`, `permit`, `delegated`, `direct`), model/upstream direct routing, visibility, model selection/refresh and Auto configuration/test requests. The integration guide distinguishes discovery from approved budgets, registration `direct` from routing `direct`, and inference keys from VOS management identity.
- On the ARM build host: 183 backend tests passed; four pre-existing external-service tests remained ignored. Frontend tests, type checking and production build passed; the release workflow independently repeated these checks.
- Upgraded 229 through VOS to 0.0.98, retaining its `thor-spark` profile and shared model directory. A temporary HTTP fixture verified an actionable `SCHEDULER_BINDING_MISSING` 503 for unbound managed inference; registration `scheduler.mode=direct` then passed OpenAI and Anthropic ordinary/SSE requests. Heartbeat hide/full-snapshot recovery, model/upstream routing updates and the installed OpenAPI fields passed. Test registration and container were removed.
- Verified application guide jumps in Chinese and English on 229. Updated both canonical Feishu guides with all 304 operation references, configuration and node JSON examples, permission/error explanations, two matching-language screenshots each and 17 valid internal navigation links per guide. Downloaded screenshot bytes matched the uploaded originals. Existing unrelated guide content was preserved.


## 2026-11-09 · 0.0.99 settings parity and model Key responses

- Published [0.0.99](https://github.com/ictrektech/V-Scheduler/releases/tag/v0.0.99); [workflow 42586027238](https://github.com/ictrektech/V-Scheduler/actions/runs/42586027238) completed both release and App Store publication. Package inspection verified the final ARM/AMD `20261109_parity99` images. Upgraded 229 through VOS, preserving its original profile and shared directory.
- Registration `scheduler.mode=direct` now normalizes to the same `routing.direct` setting read/written by the upstream UI/API. Regression tests cover concurrency/circuit behavior, UI-equivalent off, explicit re-registration, ordinary heartbeat and restart/snapshot restoration. Recovery preserves persisted routing settings and model keys instead of reapplying an old snapshot's key-generation request.
- Backend tests: 184 passed, four existing external-service tests ignored. Frontend tests, type checking and production build passed, repeated by release CI.
- On 229, 34 ordinary/streaming OpenAI and Anthropic requests verified personal/model keys, VOS identity, public arbitrary/missing credentials, private isolation, replacement and revocation. Live response assertions verified generated keys return `model_access_keys[].api_key`, custom assignment does not echo it, and revocation returns `key:null`.
- A separate temporary service passed four OpenAI/Anthropic ordinary/SSE calls after registration direct. The actual VOS UI showed direct checked, switched it off, and the API read back false with managed admission restored. Ordinary and full recovery heartbeats retained false and the original generated model key. API re-enabling was visibly reflected in the UI. Temporary services/containers were removed and test keys revoked.
- Updated application and repository guides/OpenAPI with full Key request/response examples and retrieval restrictions. Both canonical Feishu guides have matching Chinese/English 0.0.99 screenshots, corrected direct semantics and 18 valid navigation links per language; uploaded screenshot bytes were verified by downloading and hashing them.
