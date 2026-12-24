# VOS packaging and release

A single `v-scheduler` service image contains the Rust controller/Agent and compiled UI. Controller profiles: `amd → AMD_with_cuda → amd_YYYYMMDD`, `arm → ARM_with_cuda → arm_YYYYMMDD`. The image itself requires no GPU; NVIDIA Agents use the host's supported NVIDIA runtime with `compute,utility` driver capabilities.

1. Commit/push verified application code and the VAI submodule reference.
2. Rsync the local checkout to the matching build host's `~/dev/repos/V-Scheduler`. Do not run Git on the host. The image script stages Docker inputs under `~/dev/build/V-Scheduler/images/<profile>`.
3. Run `./build_image.sh --sheet AMD_with_cuda` or `--sheet ARM_with_cuda` on that host. `--dry-run` prints the plan without reading credentials or contacting external services. Actual runs build with buildx `--load --provenance=false --sbom=false`, push the image, inspect its registry manifest, and write/read back the tag in the fixed release spreadsheet, column `v-scheduler` (hyphens). Authentication comes from the build host's write-capable `~/.feishu.json`. Rust dependencies compile offline from the SWR image `v-scheduler-rust-builder:1.97-{amd64,arm64}`, which the script uses by default; override with `SCHEDULER_RUST_BUILD_IMAGE` and `SCHEDULER_CARGO_OFFLINE`. After changing `Cargo.lock`, refresh that builder on each architecture with `docker/build_rust_builder.sh`. To use a verified mirror for the build bases, set `SCHEDULER_DEBIAN_IMAGE` and `SCHEDULER_GO_BUILD_IMAGE` to the architecture-matched Debian Bookworm and Go Bookworm images.
4. After all required profile publications and Feishu updates succeed, run `./ictrek.app/scripts/update_version.sh patch` locally in a clean checkout. It checks local and remote trigger/public tag collisions and atomically pushes the version commit with `vos-v-scheduler-vX.Y.Z`. It never creates `vX.Y.Z`; CI owns the public tag.
5. Check the GitHub workflow, public release artifact `v_scheduler_X.Y.Z_pull.tar`, and App Store publication. Update/push the final VAI submodule reference. A triggered workflow is not a successful release.

The workflow runs protocol/frontend checks, reads images from Feishu, renders the package, creates release notes/public tag/release and publishes directly to the asset manager using Console OIDC. Required secrets: `FEISHU_APP_ID`, `FEISHU_APP_SECRET`, `VOS_APPSTORE_URL`, `VOS_CONSOLE_USERNAME`, `VOS_CONSOLE_PASSWORD`. The spreadsheet ID is a fixed identifier in code, never a secret.

Package assembly, archive verification, and version updates use the locked Rust tools under `tools/package-tools` to resolve Feishu image tags and published app dependencies, render package templates, and verify the staged manifest in the archive. Run their regression suite with `cargo test --locked --manifest-path ictrek.app/tools/package-tools/Cargo.toml`.

Registry verification uses `docker buildx imagetools inspect --raw` for both Docker schema 2 and OCI manifests, including on build hosts whose older `docker manifest inspect` command cannot read OCI images.

Keep the three store inputs in the restricted vos-appstore environment. App Store publication runs in a separate job that downloads the published GitHub asset. If only that job fails, rerun the failed job. For an already published GitHub version, resume without rebuilding or bumping:

```sh
gh workflow run vos-release.yml --repo ictrektech/V-Scheduler --ref main -f version=0.0.1
```

Manual dispatch publishes the existing package to App Store only; it does not change the public tag or replace the GitHub asset.

Use `v0.0.3` or later: earlier packages omitted required profile descriptions and were skipped by VOS catalog parsing. Version 0.0.3 supplies `profiles[].description`, uses the supported `system` category, and adds packaging guards. Its complete manifest passes the native VOS parser, and the tc229 VOS App Store search displays the published app.

`package.sh` is for the existing CI package flow. It reads `~/.feishu.components.json`, falling back to `~/.feishu.json`, renders every template and image variable, includes Agent project templates and localized READMEs, then verifies outer/inner structure. It is not a substitute for image publication. The outer tar contains only `app.tar.gz`.

For standalone or pre-provisioned deployments, prepare `${VOS_APP_STORAGE_PATH}/config` with `controller.json` and `database.env` (`SCHEDULER_DATABASE_URL=...`), directory mode 0700 and file mode 0600. There is no extra public-directory selection. Use a dedicated PGV database/ordinary role or a separately managed PostgreSQL endpoint. Do not place credentials in public app configs. VOS users install and manage the App only. Remote nodes reuse their owning VOS app’s inventory and monitoring; no per-machine Agent installation is a user step. Remote scheduling control stays disabled until the App adapter is verified.

Initial release `v0.0.1` has AMD64/ARM64 images (`amd_20261013` / `arm_20261013`) published and recorded in Feishu, plus a GitHub pull package. Both native images passed isolated PostgreSQL migration, authenticated API and UI startup checks. App Store publication succeeded through [the existing-package dispatch](https://github.com/ictrektech/V-Scheduler/actions/runs/38341855065), confirming `com.ictrek.v-scheduler@0.0.1`; target VOS installation, authentication and multi-node deployment remain unverified.

VOS installation does not require `database.env` at Compose creation time. Missing configuration starts a first-use setup server. The UI uses the current VOS login, and the backend verifies an enabled `system_admin` through `/v1000/user/check`. PGV and Scheduler both use the VOS-injected `VOS_POSTGRES_PASSWORD` for first-use provisioning; the VOS app-detail API masks this secret and is used only to check PGV installation state. Setup creates an ordinary random owner role and isolated `v_scheduler` database. For an older PGV with a different password, run `sudo v-scheduler prepare-pgv` on that VOS host, then open or retry V-Scheduler. This host-only fallback copies the running PGV credential as a mode-0600, one-use handoff in Scheduler App Storage; the controller removes it after successful setup. Setup refuses to take ownership of an unrelated database and never falls back to VOS's platform database. The VOS router is a single page, matching the actual V-Router package.

Build hosts may reuse a verified Rust 1.97 SDK cache with `SCHEDULER_RUST_BUILD_IMAGE=<local-cache-image>`; `SCHEDULER_CARGO_OFFLINE=1` refuses downloads when its Cargo registry is complete. These affect only the build stage; the runtime remains Debian and the source is copied from the synchronized checkout. The default remains the official Rust 1.97 image.

All runtime services use `pull_policy: missing`: installed images start without a registry connection, including VOS versions whose create/readiness steps run `docker compose up` without `--pull never`. Each image build now generates a unique platform/date/suffix tag; never overwrite a published tag. An explicit `SCHEDULER_IMAGE_TAG_SUFFIX` must also identify a new build. Publish changed images under new tags and record them in Feishu so upgrades fetch the new image instead of reusing an older cached tag. Packaging-only releases reuse the exact verified published images.

The Scheduler Rust process embeds Router and model management. Every profile has four containers: Scheduler plus QA, embedding and rerank Ollama. All legacy gateway/model-management aliases and host ports remain mapped to Scheduler. The shared models directory is the same installation-selected mount at `/data`; gateway state remains at `/gateway-data`. Publish only `v-scheduler` AMD/ARM images for unified service changes; reuse the original profile-specific `ollama_server` image.

## V-Voice transcription deployments

With a VOS user token, list models using `GET /api/v1/models` or `GET /v1/models`. A ready V-Voice deployment appears in the V-Voice group as `v-voice/<model>@deployment-<id>`. A caller can pass that exact ID to `POST /v1/audio/transcriptions` to select the deployment. The response identifies the execution node, executor and deployment. A VOS administrator can enable or cancel direct admission in Models & Providers → V-Voice → the deployment row’s Model settings. With PUT /api/v1/model-routing, pass the complete v-voice/<model>@deployment-<id> catalog alias as model_id. The policy applies to transcription tasks for that deployment awaiting assignment. Node readiness, executor budgets and hard resource limits still apply. The original `v-voice/<model>` continues to select the primary instance.

使用 VOS 用户令牌调用 `GET /api/v1/models` 或 `GET /v1/models`。就绪的 V-Voice 部署会显示在 V-Voice 分组，模型 ID 为 `v-voice/<model>@deployment-<id>`。在 `POST /v1/audio/transcriptions` 传入该 ID 可指定部署，响应头返回实际执行节点、执行器及部署。原 `v-voice/<model>` 仍指向主节点。

## Ollama OCR model catalog

V-Scheduler classifies Ollama GLM-OCR as OCR-only on the primary and worker nodes. Its catalog record advertises `ocr` and `vision`, with `ocr` as the supported endpoint. Use `POST /v1/ocr` with multipart `model` and `image` or the existing V-Lens OCR workflows. Chat routes reject OCR-only models with HTTP 400. Visual chat models retain their normal capabilities.

V-Scheduler 将主节点和分节点中由 Ollama 提供的 GLM-OCR 标识为专用 OCR 模型。目录返回 `ocr`、`vision` 能力及 `ocr` 端点。通过 `POST /v1/ocr` 提交 multipart `model` 和 `image`，也可继续使用 V-Lens OCR。会话接口对专用 OCR 模型返回 HTTP 400，普通视觉对话模型可继续使用会话功能。

VOS 管理员可在「模型与上游 → V-Voice → 分节点模型设置」选择「直接放行」或「取消放行」。通过 PUT /api/v1/model-routing 操作时，分节点的 model_id 使用目录中的完整 v-voice/<model>@deployment-<id>。开关仅影响该部署尚未分配的转写任务。放行后仍校验节点状态、执行器预算和硬资源上限。

### Deployment model keys and metadata

In **Models & Providers → V-Voice → Model settings**, a VOS administrator can create a **Model access key**, select **Applicable domains**, and edit the capabilities advertised by each ready deployment. The gateway validates external keys before forwarding the request to the selected worker. Send the full alias in multipart `POST /v1/audio/transcriptions` with `Authorization: Bearer <key>`. Place the key in a protected environment variable, then call the gateway the same way as with a user bearer. Capabilities can be restricted to a subset of those supported by the model. Restore the discovered labels using **Rediscover upstream capabilities**.

在「模型与上游 → V-Voice → 模型设置」，VOS 管理员可为每个就绪部署单独配置「模型访问 Key」「适用领域」及公开的能力标签。外部请求由主节点网关校验 Key，再转发到所选部署。调用 multipart `POST /v1/audio/transcriptions` 时，使用完整部署别名及 `Authorization: Bearer <key>`。能力可从模型实际支持的范围内勾选，通过「重新识别上游能力」恢复默认标签。

Image Studio lists each ready placement as `image-studio/<model>[@<variant>]@deployment-<id>`. Submit it to the listed image generation, image edit, or video generation route. A Key-authenticated request returns a job ID. Pass that ID, the same Key and the full alias (URL-encoded as `model`) to `GET /v1/images/jobs/{id}` and then to `GET /v1/images/jobs/{id}/{filename}` for each output. See the in-app **API documentation** for statuses, supported operations, and errors.

Image Studio 就绪部署的完整 ID 为 `image-studio/<model>[@<variant>]@deployment-<id>`。使用目录列出的图像生成、图像编辑或视频生成端点提交。用 Key 提交时返回任务 ID。此后用同一把 Key，将完整部署 ID 编码到查询参数 `model`，先通过 `GET /v1/images/jobs/{id}` 查询，再通过 `GET /v1/images/jobs/{id}/{filename}` 下载产物。状态、支持的操作和错误详见应用内「API 文档」。

The Keepalived project starts with `v-scheduler keepalived`. The same binary
validates the generated configuration, runs the health hooks, and writes VRRP
state files for cluster status. The existing `KEEPALIVED_*` environment values
configure its file and RGW gateway VIPs.

### Shared store publisher

Other VOS repositories can pin `ictrektech/V-Scheduler/.github/actions/publish-vos` to a reviewed full commit SHA in a separate Ubuntu job with `contents: read` and environment `vos-appstore`. Supply the manifest ID, the GitHub version without the leading v, and the three store inputs defined in action.yml. The action checks a single .tar release asset against its GitHub digest and reads its manifest before login. Use `vos-package-tools verify-asset FILE APP_ID RELEASE_VERSION` on Linux to validate a downloaded archive without publishing. Set `VOS_APPSTORE_URL` to the direct store origin. Store the Console login in `VOS_CONSOLE_USERNAME` and `VOS_CONSOLE_PASSWORD`. Only the Console HTTPS endpoint receives the password. Use an HTTPS store origin when available to protect the temporary store cookie in transit.

## Immediate VOS publication

The release workflow submits the release digest to the central publisher and waits for the stable download to match the packaged bytes. Check the appstore job for the delivery link. If it fails, retry the failed job for the same release. Developers need no local dispatch credentials or central repository access.
