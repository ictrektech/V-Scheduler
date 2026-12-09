# 统一 OCR API / Unified OCR API

## 接入与调用

在「模型与上游 → 添加单个模型」添加 OCR 后端。保存后从模型目录复制完整模型 ID，例如 `paddle/pp-ocr-v5`。打开模型的「调用方式」可复制请求示例。完整参数和响应见「API 文档 → 模型与网关 API → POST /v1/ocr」。

| 后端 | 设置 | 上游请求 |
| --- | --- | --- |
| PaddleOCR Serving（PaddleX 通用 OCR 基础服务化） | 选择 `paddleocr`，填写服务根地址和该服务的唯一模型 ID。每个服务实例登记一个模型 | `POST /ocr`，网关发送 Base64 图片 |
| Immich ML Server | 沿用 `ml_server`，选择已有 OCR 模型。自定义模型需声明 `ocr` 能力 | `POST /predict`，发送检测和识别条目及图片 |
| OpenAI 兼容视觉后端 | 选择 `openai` 或 `chat_completions`，显式声明 `ocr` 和 `vision` 能力，声明确实支持的 `chat_completions` 或 `responses` 接口 | 网关使用实际支持的视觉接口提取文字。两者都有时使用 Chat Completions。Responses 要求 `openai` 协议 |

PaddleOCR 的「检查配置」校验地址和模型配置。保存后用图片调用确认后端可用。通过管理 API 接入时，向 `POST /api/v1/upstreams` 提交协议、服务地址及 `models`。例如 `{"name":"Paddle","protocol":"paddleocr","base_url":"http://paddleocr:8080","models":[{"id":"pp-ocr-v5"}]}`。OpenAI 兼容模型的 `models` 项示例为 `{"id":"vision-model","capabilities":["ocr","vision"],"endpoints":["chat_completions"]}`。

使用 VOS 用户令牌或有权调用对应模型的 V-Scheduler Key。网关按目录可见性和已有调度策略处理请求。应用容器在 `vos_default` 网络中可用以下地址。其他客户端可用 VOS 应用网关，或将地址替换为「调用方式」显示的内网地址。

```sh
curl -fsS http://v-scheduler:8080/v1/ocr \
  -H "Authorization: Bearer $ACCESS_TOKEN" \
  -F 'model=paddle/pp-ocr-v5' \
  -F 'image=@scan.png'
```

要自动选模型，以管理员身份打开「Auto 自动选型 → 推理能力 → 文字识别（OCR）」，勾选 OCR 模型并保存。留空时，从调用者可见且通过云端许可和准入检查的 OCR 模型中自动选择。调用时把上例替换为 `-F 'model=auto'`，其余字段保持一致。响应正文的 `model` 和响应头 `X-VScheduler-Auto-Model` 都给出实际模型 ID。无可用候选返回 503。管理 API 可设置 `capability_candidates.ocr`，见 [Auto API](auto-routing.md#按推理能力配置--configure-by-inference-capability)。

每次上传一张 PNG、JPEG 或 WebP，最大 10 MiB。接口同步返回 `object: "ocr.result"`、`model`、按识别顺序换行拼接的 `text`、`coordinate_space` 和 `blocks`。每个块含 `text`、`polygon` 和 `confidence`。Immich 的坐标使用 `normalized`（0 到 1），PaddleOCR 使用原图 `pixels`。置信度范围为 0 到 1。缺少的多边形或置信度为 `null`，视觉语言模型只返回文字，`coordinate_space` 为 `null`。没有识别到文字时返回空字符串和空数组。上游返回无效、拒答或截断结果时返回 HTTP 502。旧版 `POST /v1/ml/predictions` 仍返回 Immich 原格式。

## Connect and call

Go to **Models & upstreams → Add single model** and add an OCR backend. Copy its qualified ID from the catalog, such as `paddle/pp-ocr-v5`. Open the model's invocation examples for a copyable request. See **API Documentation → Model and Gateway API → POST /v1/ocr** for the full contract.

| Backend | Configuration | Upstream request |
| --- | --- | --- |
| PaddleOCR Serving (PaddleX basic general OCR serving) | Select `paddleocr`, enter the service root and register one model per serving instance | `POST /ocr` with a Base64-encoded image |
| Immich ML Server | Use `ml_server` and an existing OCR model. Declare the `ocr` capability for a custom model | `POST /predict` with detection and recognition entries and the image |
| OpenAI-compatible vision backend | Select `openai` or `chat_completions`. Declare `ocr` and `vision` capabilities and the supported `chat_completions` or `responses` endpoint | Uses the supported vision endpoint to transcribe text. Chat Completions takes precedence if both are declared. Responses requires the `openai` protocol |

**Check configuration** validates the PaddleOCR URL and model settings. Send an image to verify the backend after saving. For API registration, send the protocol, service URL and `models` to `POST /api/v1/upstreams`. For example, use `{"name":"Paddle","protocol":"paddleocr","base_url":"http://paddleocr:8080","models":[{"id":"pp-ocr-v5"}]}`. An OpenAI-compatible entry can declare `{"id":"vision-model","capabilities":["ocr","vision"],"endpoints":["chat_completions"]}`.

Use a VOS user token or V-Scheduler Key with access to the selected model. Catalog visibility and scheduling still apply. Use the example above from an application container on `vos_default`. From other clients, use the VOS application gateway or the LAN address shown in the invocation examples.

For automatic selection, sign in as an administrator and open **Auto routing → Inference capability → Text recognition (OCR)**. Select candidates and save. Leave the list empty to use any visible OCR backend that meets cloud access and admission rules. Change the example to `-F 'model=auto'` and keep the image field. Both the response `model` and the `X-VScheduler-Auto-Model` header identify the selected model. If no candidate is eligible, the gateway returns 503. Set `capability_candidates.ocr` for API-based configuration. [Auto API](auto-routing.md#按推理能力配置--configure-by-inference-capability)

Upload one PNG, JPEG or WebP image up to 10 MiB. The synchronous response contains `object: "ocr.result"`, `model`, newline-separated `text` in recognition order, `coordinate_space` and `blocks`. Each block contains `text`, `polygon` and `confidence`. Immich uses `normalized` coordinates (0 to 1). PaddleOCR uses input-image `pixels`. Confidence ranges from 0 to 1. Missing polygons and scores are `null`. Vision-language models return text only and set `coordinate_space` to `null`. An image with no recognized text produces an empty string and empty array. Invalid upstream output, refusals and truncation return HTTP 502. The existing `POST /v1/ml/predictions` continues to return the native Immich format.


## V-Lens Auto

安装支持自注册的 V-Lens 后，`GET /v1/models` 会列出 `v-lens-auto`。在上面的 OCR 调用示例中设置 `model=v-lens-auto`，上传一张 PNG、JPEG 或 WebP（最大 10 MiB）。网关经 V-Lens 内部 OCR 端点执行级联，返回统一 OCR 文本和文本块。调用者的有效凭证仅转给该受限的内网端点，用于保持下游 OCR 模型的访问权限。两条 V-Lens Auto 请求同时运行时，新增请求返回 429。后端超时返回 504。希望 V-Scheduler 的通用 `auto` 考虑该模型时，请在「Auto 自动选型 → 推理能力 → 文字识别（OCR）」显式勾选它。

After a compatible V-Lens registers, `GET /v1/models` lists `v-lens-auto`. Use `model=v-lens-auto` in the OCR example with a single PNG, JPEG, or WebP up to 10 MiB. The gateway invokes V-Lens's OCR cascade and returns unified text and blocks. The caller's valid credential is passed only to this bound internal endpoint to preserve downstream model access. Two cascades may run concurrently; excess requests return 429. An upstream timeout returns 504. To use the model with V-Scheduler's global `auto`, explicitly select it under **Auto routing → Inference capability → Text recognition (OCR)**.

A VOS administrator registers `service_id=v-lens-auto` through `POST /api/v1/registrations` with `protocol=paddleocr`, the fixed internal origin `http://v-lens:18080/ocr-auto`, an endpoint key, and one `models[]` entry whose `id` is `v-lens-auto`. The ordinary registration and heartbeat contract applies. HTTP 403 denotes insufficient registration privilege and 400 denotes an invalid registration binding.
