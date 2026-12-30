# V-Scheduler complete API integration

Follow the [application-owned integration workflow](application-backend-deployment.md#应用内接入流程--application-owned-integration) to select nodes, deploy backends, verify weights, register models and execute on the selected node from your application.

Use the [Remote Ollama integration](remote-ollama.md) for grouped Ollama deployment, target downloads, NFS and SSH transfers, model lifecycle and node-specific inference. In the app, open **API Documentation → Scheduling Management API → Remote Ollama** for the request fields and response schemas.

VOS administrators can open Weight management → Model integration status to see weight progress, service status, and where requests go. Built-in Ollama shows the local VOS host. External services show the host the gateway connects to. If the upstream uses a proxy, the physical node behind it cannot be verified. Remote weights are marked as managed by the upstream. Select a model in Models & providers, click Test, and send a Playground request. Return to the status page for the selected upstream, result, and time. Playground identifies connection, authentication, model loading, or timeout failures and reports reachability. The latest result per model and upstream survives reload for the same signed-in identity in this browser. Clearing site data or disabling local storage can prevent recovery after reload.

GET /api/v1/model-lifecycle requires a VOS administrator. download is null or contains phase and progress from 0 to 1; model_running is a boolean or null; upstream_models uses weight_source upstream or unlinked. POST /api/v1/upstreams/probe can return diagnosis and test_diagnosis with code and reachability (reachable, unreachable or unknown). Playground calls the normal /v1 APIs. The UI reads id, source, and base_url from the existing GET /api/v1/upstreams endpoint and shows only the host and port from the address. It scopes browser results using auth_method and identity.sub from GET /api/v1/auth/me. Up to 200 model/upstream results are kept with their timestamp and host. Prompt and response text are omitted. The API contract is unchanged.

## PGV setup status

Open V-Scheduler in VOS as an enabled system administrator to trigger first-time setup. The page polls status and lets you retry a failed setup request. Restarts reuse the database. If the configured database or account is unavailable, restore the original database or correct its connection settings.

Append `/setup` to the gateway base `/scheduler/api/v1` or the same-origin VOS base `/api/com.ictrek.v-scheduler/scheduler/api/v1`. There are no request parameters. Public GET returns HTTP 200 JSON with `code: "OK"` and `data` containing booleans `ready` and `database_ready`, a string `version`, and an optional `error_code` (`TEMPORARILY_UNAVAILABLE` or `SCHEDULER_DATABASE_RECOVERY_REQUIRED`). A false readiness value without an error code indicates setup can be requested. POST is available during setup and requires `Authorization: Bearer <VOS administrator token>`; an empty JSON object is accepted. HTTP 200 `{"code":"OK","data":{"ready":true}}` means provisioning succeeded; poll GET for controller readiness. The identity check returns `VOS_ADMIN_REQUIRED` with 401, 403, or 503. Provisioning failure returns 503 `PGV_SETUP_UNAVAILABLE`. A credential mismatch returns 503 `PGV_CREDENTIAL_REQUIRED` and requires a one-use handoff. POST returns 405 while the controller starts or after it is ready.

## Navigation and contract fields

In the application open **API Documentation**. Choose **Model & Gateway API**, **Scheduler Management API**, **Model Management API**, or **Application Integration**. Use the quick index/search and expand an operation to inspect path/query/header parameters, required/default/enum values, nested bodies and every declared response status/content type. OpenAPI download and shared-schema references are supplied in the same view. This is the delivered implementation contract, not an unversioned endpoint list.

The source contracts are [gateway](https://github.com/ictrektech/V-Scheduler/blob/main/api/router-openapi-en.json), [controller](https://github.com/ictrektech/V-Scheduler/blob/main/api/openapi-v1.json), and [weights](https://github.com/ictrektech/V-Scheduler/blob/main/api/model-management.openapi.json). The operation catalogue below identifies all three namespaces; they must not be interchanged. Gateway management and the controller both use `/api/v1` relative to **different** base addresses.

## Canonical addresses and compatibility

| Function | Recommended Docker address | Default host mapping |
| --- | --- | --- |
| Unified inference and gateway management | `http://v-scheduler:8080` | `http://<HOST>:22888` |
| Controller direct API | `http://v-scheduler:38120/api/v1` | `http://<HOST>:38120/api/v1` |
| Controller through unified gateway | `http://v-scheduler:8080/scheduler/api/v1` | `http://<HOST>:22888/scheduler/api/v1` |
| Weight and inference-service management | `http://v-scheduler:6005` | `http://<HOST>:36005` |
| QA Ollama native / compatible API | `v-scheduler-ollama:11434` / `:11535` | `<HOST>:12434` / `:12535` |
| Embedding Ollama native / compatible API | `v-scheduler-ollama:11435` / `:11536` | `<HOST>:12435` / `:12536` |
| Rerank Ollama native / compatible API | `v-scheduler-ollama:11436` / `:11537` | `<HOST>:12436` / `:12537` |

All external ports are installation-dependent; copy the actual **API Documentation → Application Integration** address table. Frontend same-origin gateway base is `/api/com.ictrek.v-scheduler`; controller appends `/scheduler/api/v1`. The canonical host is `v-scheduler`. Compatibility names such as `v-router`, `v-scheduler-gateway`, `v-scheduler-backend`, `v-scheduler-frontend` and `v-scheduler-model-hub` point to the appropriate existing unified service/listener; they do not represent separate router/weight containers. Keep old saved clients working, but recommend the canonical address for new integrations. Ollama aliases identify separate execution containers.

## VOS identity, public/private models and inference Keys

An authorized VOS user access token works for discovery and inference. OpenAI clients use `Authorization: Bearer $TOKEN_OR_KEY`; Anthropic accepts `x-api-key: $TOKEN_OR_KEY`. Personal inference Keys act as their owning VOS user with their allowed model scope; model Keys act only for their bound model. They do **not** grant management privileges. An upstream provider credential is stored on the upstream and used only by V-Scheduler to call that provider; clients use Scheduler-issued Keys, not the vendor secret.

Public models accept no Key, a valid Key, or an arbitrary/invalid placeholder Key. An invalid Key gains anonymous public-only access and never gains private access. Private models require an entitled VOS identity, personal Key or valid model Key. Visibility and direct admission are separate controls: making a model public does not approve compute resources. Existing models/upstreams can be edited between public/private using the corresponding owner/admin configuration operation.

Open **Advanced → API Keys** to create/list/revoke personal Keys after installation. No reinstall is required. Key management and model-specific Key assignment require the appropriate VOS owner/admin identity; use that identity for management calls, not an inference Key. Port6005 weight management has no independent API authentication; restrict it to a trusted management network. A gateway Key does not protect direct port6005.

## Create, set, rotate and revoke Keys through the API

```bash
GATEWAY='http://<HOST>:22888'
# VOS_TOKEN is the authorized owner's VOS access token, provided privately.
curl --fail-with-body -H "Authorization: Bearer $VOS_TOKEN" -H 'Content-Type: application/json' \
  -d '{"name":"external-agent","expires_in_days":30}' "$GATEWAY/api/v1/api-keys"
```

Creation returns the generated value in `api_key`, with safe record metadata in `key`. Copy the secret privately; list/metadata reads never retrieve the full value or its hash. DELETE `/api/v1/api-keys/{id}` revokes the record immediately and returns a JSON acknowledgement (not204). To rotate a personal Key, create a replacement, change the client and revoke the old one.

For a model-specific Key use PUT `/api/v1/models/access-key` with `upstream_id`, `model` and `access_key`. `access_key:true` generates a new secret and returns it once; a caller-supplied string sets that value without echoing it back; null/false clears the Key and the response's key is null. Generated per-model results are in `model_access_keys`, each with its bound model and record metadata. Never treat an absent `api_key` in a custom-set response as a failure. The creation/reset response is the only place to read a generated secret; later list/read responses contain metadata only. Setting a replacement revokes the old model Key. A model Key for one private model cannot read a different private model.

Model registration can include `access_key:true` or a custom Key policy in the same POST; explicit re-registration can set/change it. Omission preserves an existing binding rather than silently clearing it. Provider `api_key` is an entirely different field and never becomes a client's access Key. See the operation schemas for per-model maps, TTL bounds and ownership checks.

## Add upstreams, edit models and identify capabilities

Open **Models & Upstreams** or the first-page **Configure upstream models** action. One configuration is shared by VOS apps according to permissions. Models are grouped by upstream/application source; source editing, routing/admission and advanced actions belong to the source card, while metadata, visibility, capabilities/endpoints and model overrides remain in model settings. Downloads and selected weight files are in **Weight Management**. A manually added model still has its upstream URL/identity.

POST `/api/v1/upstreams` creates a persistent cloud/manual source (201); use its returned ID for edit/refresh/routing/delete. Provider presets are deduplicated from Models.dev; directory entries describe available integrations, not proof of an account's entitlement. Existing native pi-ai execution handles its provider-specific authentication/OAuth where configured; transparent compatible protocols remain available. Vendor Keys/private OAuth credentials are write-only and are not returned by management reads. Mainland-network restrictions may block foreign provider APIs even when local configuration is correct: test connectivity separately and use an authorized reachable endpoint.

GET `/v1/models` returns canonical inference IDs. GET gateway `/api/v1/models` returns richer per-upstream records: native `id`, canonical `qualified`, `upstream_id`, capabilities/endpoints and routing metadata. Use `qualified` for normal inference. To pin an upstream explicitly, use its native model ID with `X-VRouter-Upstream: <upstream_id>`. Different upstream prefixes retain separate same-name models; do not reverse a hostname/IP or reconstruct a qualified ID yourself. Old stored IDs are accepted for compatibility while new display/save uses canonical IDs.

PATCH gateway `/api/v1/models` edits metadata; explicit capability/endpoints override detection. Ollama uses `/api/show` for completion/vision/tools/thinking/embedding/rerank/decision where actually supported, and retains manual overrides until re-identification is requested. A plain upstream model list may omit capabilities; do not declare tools/vision merely because a model is conversational. Explicit dedicated endpoints take precedence over chat defaults. Jev uses `decision`/`systemone`; OpenAI Decisions uses `decision`/`decisions` and is not a chat model.

## Registration and scheduling policies

POST `/api/v1/registrations` registers/discovers a service. Registration is **not** budget approval. `service_id` identifies that instance consistently across its weight-management card, gateway route and executor binding. Automatic discovered/registered sources heartbeat; persistent manually configured upstreams do not require a lease heartbeat.

Ready V-Voice models inherit the application budget by default. For managed local routing, a private gateway `scheduler.local.json` may supply a shared permit policy in `upstreams[upstream_id]`; a specific `models[upstream_id/model_id]` entry takes precedence. The shared policy uses the same `mode`, `executor_id`, `completion`, `max_input_bytes`, and optional `limits` fields as a model policy. For built-in VOS application bindings, an application resource policy in `/config/app-approvals.json` can omit `model_id` to apply to ready models with the matching task type, hardware, profile and execution settings. Applications still acknowledge their binding before use. Inference paths, request bodies, response schemas and error codes are unchanged.


The administrator-only `scheduler` policy accepts:

| mode | Meaning |
| --- | --- |
| omitted | Managed service; needs an approved resource binding before compute |
| direct | Same upstream `routing.direct` setting; bypass permits, budgets, route concurrency and circuit-breaker checks; ownership, pause and protocol checks remain |
| cloud | Explicit remote independently managed compute; no local reservation, but ordinary gateway routing controls still apply |
| permit | Approved `executor_id`, `completion:"synchronous"`, matching per-model resource budget |
| delegated | Native application owns asynchronous completion and confirmed stopping |

PUT `/api/v1/upstreams/{id}/routing` replaces the whole routing configuration, including `weight,max_inflight,disabled,direct`. Encode the upstream ID as one URL path segment (for example, `v-scheduler%2Follama-qa`). Model-level PUT `/api/v1/model-routing` uses internal `upstream_id/native_model_id` plus `direct`; setting false removes the model override but cannot override an upstream-wide direct setting. A normal heartbeat does not overwrite an operator's routing change. Explicit re-registration with a policy is a configuration change. A missing binding is a specific503 error, not an automatic grant of zero budget.

```json
{"service_id":"my-infer","protocol":"chat_completions","base_url":"http://my-infer:8000/v1","visibility":"private","models":[{"id":"chat-a","capabilities":["chat","completion"],"endpoints":["chat_completions"]}],"scheduler":{"mode":"cloud"},"heartbeat_timeout_seconds":90}
```

Send the saved full snapshot to `/api/v1/registrations/{returned_id}/heartbeat` at the returned heartbeat interval. It renews health or restores an entry after restart. Use explicit re-registration for model/metadata/visibility/policy changes. `healthy:false` hides a service without releasing active reservations. Default heartbeat timeout90seconds, accepted30–3600; `ttl_seconds` is the compatibility alias. A missing heartbeat removes unavailable discovery entries; it does not prove a running computation has stopped.

## Nodes, resources, application heartbeats and budgets

Use the controller base, not gateway management. VOS apps include the reporting/execution components: users must not manually deploy agents on each machine.

1. Administrator POST `/enrollments` for `node_id`, issuing a one-time invitation.
2. The embedded node component POSTs `/workers/register` using the invitation Bearer and `protocol_version:1,node_id,display_name,instance_id,boot_id,session_id,worker_token`.
3. Administrator POST `/nodes/{id}/approve` for actual capacity, resident baseline and safety reserve.
4. Node worker POST `/workers/{id}/executors` with the execution definitions, per-execution `resources` and reachable `upstream_urls`; administrator approves the current executor definition.
5. Node worker sends `/workers/{id}/heartbeat` with the matching session and real `report.observed_at`, CPU/RAM/GPU/executor-health telemetry.
6. Worker or administrator GET `/workers/{id}/resources` to read approved capacity, resident baseline, reservations, remaining budget, safety reserve and fresh telemetry.

`remaining_budget` is approved capacity minus resident baseline/unreleased reservations; actual available RAM is `report.memory_available_mib`. Independent GPU memory uses `report.gpus[].free_mib`; unified memory shares host RAM and must not be counted twice. Stale telemetry sets `telemetry_fresh=false,report=null`. Resource visibility is not a guaranteed permit. Reusing an already resident model shares its weight memory; per-request temporary/KV/workspace budgets still depend on the actual request and concurrency.

An application service identity registers its approved executors through POST `/integrations`:

```json
{"protocol_version":1,"revision":0,"executors":["approved-executor-id"],"stop_protocol":"permit-native-exit-v1"}
```

Save the returned revision and heartbeat at `heartbeat_after_seconds` using POST `/integrations/heartbeat` with that revision. Heartbeat includes pending stop commands. Registration grants no arbitrary budget or control URL. Stale application identity pauses new admission; recovery resumes only if the approved definitions still match. GET `/integrations` is self-scoped for an application and administrator-wide for an administrator. Conflicting revisions or changing executor sets with active/unreleased work return409; read state before retry. DELETE `/integrations` refuses while active work/stop requests remain. Node telemetry, application heartbeat and model discovery heartbeat serve different purposes and cannot substitute for each other.

## Queue priority, permits and confirmed stopping

Scheduler prioritizes **tasks/requests**, not permanent model importance. Administrator direct/force behavior has the documented authority boundary; ordinary applications can request allowed task priority and queue options. Priority ordering does not permit unconfirmed reclamation: cooperative preemption asks the lower-priority execution to stop/unload, preserves its resumable task state where supported, and only admits higher-priority work after native confirmation frees resources. A lower-priority task may resume/retry later according to its contract.

Synchronous/streaming approved executors use permits, renewed while computing; asynchronous apps retain their business job/output API and submit durable tasks/controlled executions. Do not reserve the same compute twice. POST `/permits/{id}/stop` requests stopping and does **not** immediately release resources. The registered executor sends `/permits/{id}/stopped` with the matching identity/execution fence only after confirming exit and unloading. Lost heartbeat, timeout or stream disconnect is not proof that resources were released. Use the returned command/revision/lease values, not a copied constant; replay must remain idempotent. Reserved ModelInfer control returns501 pending validation and does not execute a remote stop.

## Weight and inference-service management

Use the installed shared model directory selected during installation; no copying or redownloading is required to adopt prior Model Hub weights. Port6005 serves weight management and inference-service cards, not OpenAI chat. Enumerate models/files, preview selection, submit pull/update/append requests, and poll download tasks through the declared API. A selected-file download is not proof that every repository file is present; ready applies to the selected scope. Verify the required weight file(s) and actual runtime readiness separately.

Use the same instance/model mapping for a weight-management service card, gateway registration and approved executor. Load/unload, task cancellation and model deletion are different operations with different side effects. A successful HTTP submission is not a terminal task result. VOS owns the built-in three Ollama execution containers and their shared paths; external clients should normally use the unified inference gateway rather than bypass resource admission at a raw Ollama port. Direct maintenance addresses are for the appropriate trusted management workflow.

## OpenAI, Anthropic, Auto and native decision calls

OpenAI Chat Completions and Anthropic Messages can call the same compatible model even if the upstream only exposes the other chat protocol. Use the exact catalogue ID in either request. Tool/media support, context/output limits and configured upstream tool parsing still apply. Scheduler admission cannot increase an8192-token upstream context limit or enable missing vLLM tool parsing.

```bash
MODEL='<canonical id from /v1/models>'
curl --fail-with-body -H "Authorization: Bearer $SCHEDULER_KEY" -H 'Content-Type: application/json' \
  -d "{\"model\":\"$MODEL\",\"messages\":[{\"role\":\"user\",\"content\":\"Hello\"}],\"stream\":false}" \
  "$GATEWAY/v1/chat/completions"
curl --fail-with-body -H "x-api-key: $SCHEDULER_KEY" -H 'anthropic-version: 2023-06-01' -H 'Content-Type: application/json' \
  -d "{\"model\":\"$MODEL\",\"max_tokens\":128,\"messages\":[{\"role\":\"user\",\"content\":\"Hello\"}],\"stream\":false}" \
  "$GATEWAY/v1/messages"
```

For a public model omit identity or provide an arbitrary placeholder; for a private model use its allowed Key/VOS identity. Never expose a private owner token in a public curl example. Set `stream:true` and use a real SSE parser for streaming; OpenAI `[DONE]`, Anthropic `message_stop` and Responses terminal events differ. Usage-only, tool and reasoning deltas may contain no ordinary answer text. Read terminal error/incomplete states even after HTTP200.

`auto` is an always-discoverable virtual chat model, usable with both `/v1/chat/completions` and `/v1/messages`. Configure it in the UI or administrator GET/PUT `/api/v1/auto-routing`; inspect `/candidates` and use POST `/api/v1/auto-routing/test`. Local rules are the default; request type, context size, chat classifier, Jev/System One and OpenAI Decisions are selectable strategies/classifiers. Candidate visibility/admission still apply; an empty explicit list uses eligible visible chat models, while no eligible candidate returns503. The legacy enabled flag does not hide Auto.

Native OpenAI Decisions uses `/v1/decisions` with `model,input,questions[]` and `answers[]`; Jev uses `/v1/systemone` with `model,state,questions` and name-keyed answers. Choice task/complexity/confidence mapping is documented by the corresponding schema; OpenAI bridge validates choice/confidence and named answers, while media or unsupported question types must use native Decisions. These are classifiers, not ordinary chat models. Preserve their native usage/probability/confidence fields and explicit capability/endpoints.

## Errors, retry and diagnostics

Use HTTP status plus the gateway's `code,category,msg,data,request_id,error` fields where returned. Native upstream errors may retain another JSON shape or be non-JSON; controller errors and weight errors follow their own schemas. Missing binding/budget is503 with a specific cause, resource/queue saturation is429, permission/identity errors401/403, state/revision conflict409, and reserved operations501. Read the documented response for each operation; do not treat these namespaces as one universal envelope.

Transient VOS login expiry is automatically renewed where the app bridge supports it; user-facing screens retain useful state while technical detail goes to **Advanced → Diagnostic Logs**. An expired VOS token is not an upstream model capability error. Writes and model/task submissions have operation-specific idempotency: after a timeout query current state before repeating a destructive or expensive action. Do not infer cancellation or freed resources from a single successful retry. Mainland-network restrictions can independently block foreign upstreams; local management success is not a remote connectivity test.


## Gateway — base http://v-scheduler:8080

For V-Voice gateway models with a Scheduler binding, GET `/api/v1/models` and GET `/v1/models` include optional `execution_placement` on each corresponding row. Its string fields are `node_id` (Scheduler node ID), `executor_id` (Scheduler executor ID) and `backend_id` (gateway backend ID, currently `app-v-voice`). Submit the model ID returned by the catalog.

| Method | Path | Operation |
| --- | --- | --- |
| GET | `/api/v1/apidoc` | API documentation data |
| GET | `/api/v1/auth-probe` | Authentication diagnostics |
| GET | `/api/v1/auth/me` | Verify caller identity |
| GET | `/api/v1/voice/compute/placements` | List V-Voice execution placements |
| POST | `/api/v1/voice/compute/transcriptions` | Transcribe on a selected V-Voice deployment |
| GET | `/api/v1/models` | Model list with metadata |
| PATCH | `/api/v1/models` | Update model metadata |
| GET | `/api/v1/openapi.json` | OpenAPI 3.1 contract |
| POST | `/api/v1/registrations` | Register or update an inference backend |
| DELETE | `/api/v1/registrations/{id}` | Unregister an inference backend |
| POST | `/api/v1/registrations/{id}/heartbeat` | Renew a registration lease |
| POST | `/api/v1/scenes/detect` | Detect video scenes synchronously |
| GET | `/api/v1/status` | Gateway status |
| GET | `/api/v1/upstreams` | Upstream list |
| POST | `/api/v1/upstreams` | Add a cloud or manual upstream |
| POST | `/api/v1/upstreams/probe` | Probe a cloud/manual upstream |
| DELETE | `/api/v1/upstreams/{id}` | Delete a cloud or manual upstream |
| PUT | `/api/v1/upstreams/{id}` | Update a cloud or manual upstream |
| POST | `/api/v1/upstreams/{id}/refresh` | Refresh upstream models |
| PUT | `/api/v1/upstreams/{id}/routing` | Configure upstream scheduling |
| GET | `/api/v1/usage` | Usage statistics |
| GET | `/api/v1/video-structure/status` | Video structure discovery status |
| POST | `/api/v2/scenes/detect/jobs` | Submit a scene detection job |
| GET | `/api/v2/scenes/detect/jobs/{job_id}` | Query a scene detection job |
| POST | `/api/v2/video/describe/jobs` | Submit a scene description job |
| GET | `/api/v2/video/describe/jobs/{job_id}` | Query a scene description job |
| POST | `/api/v2/video/structure/jobs` | Submit a video structure job |
| DELETE | `/api/v2/video/structure/jobs/{job_id}` | Release a video structure artifact |
| GET | `/api/v2/video/structure/jobs/{job_id}` | Query a video structure job |
| GET | `/api/v2/video/structure/jobs/{job_id}/artifact` | Download a video structure artifact |
| GET | `/healthz` | Health check |
| DELETE | `/v1/assistants` | assistants · pinned upstream forwarding |
| GET | `/v1/assistants` | assistants · pinned upstream forwarding |
| PATCH | `/v1/assistants` | assistants · pinned upstream forwarding |
| POST | `/v1/assistants` | assistants · pinned upstream forwarding |
| DELETE | `/v1/assistants/{resource_path}` | assistants · pinned upstream forwarding |
| GET | `/v1/assistants/{resource_path}` | assistants · pinned upstream forwarding |
| PATCH | `/v1/assistants/{resource_path}` | assistants · pinned upstream forwarding |
| POST | `/v1/assistants/{resource_path}` | assistants · pinned upstream forwarding |
| DELETE | `/v1/audio` | audio · pinned upstream forwarding |
| GET | `/v1/audio` | audio · pinned upstream forwarding |
| PATCH | `/v1/audio` | audio · pinned upstream forwarding |
| POST | `/v1/audio` | audio · pinned upstream forwarding |
| POST | `/v1/audio/music/generations` | Music generation (OpenAI-style extension) |
| GET | `/v1/audio/speakers` | Speaker library |
| POST | `/v1/audio/speakers/identify` | Speaker identification 1:N |
| POST | `/v1/audio/speakers/verify` | Speaker verification 1:1 |
| POST | `/v1/audio/speech` | Text-to-speech |
| POST | `/v1/audio/streaming/transcriptions` | Streaming ASR (HTTP chunked upload) |
| GET | `/v1/audio/streaming/ws` | Streaming ASR (realtime WebSocket) |
| POST | `/v1/audio/transcriptions` | ASR transcription (hotword text, files and boost scores) |
| POST | `/v1/audio/translations` | Audio translation |
| GET | `/v1/audio/voices` | TTS voice list |
| DELETE | `/v1/audio/{resource_path}` | audio · pinned upstream forwarding |
| GET | `/v1/audio/{resource_path}` | audio · pinned upstream forwarding |
| PATCH | `/v1/audio/{resource_path}` | audio · pinned upstream forwarding |
| POST | `/v1/audio/{resource_path}` | audio · pinned upstream forwarding |
| DELETE | `/v1/batches` | batches · pinned upstream forwarding |
| GET | `/v1/batches` | batches · pinned upstream forwarding |
| PATCH | `/v1/batches` | batches · pinned upstream forwarding |
| POST | `/v1/batches` | batches · pinned upstream forwarding |
| DELETE | `/v1/batches/{resource_path}` | batches · pinned upstream forwarding |
| GET | `/v1/batches/{resource_path}` | batches · pinned upstream forwarding |
| PATCH | `/v1/batches/{resource_path}` | batches · pinned upstream forwarding |
| POST | `/v1/batches/{resource_path}` | batches · pinned upstream forwarding |
| DELETE | `/v1/chat/completions` | chat/completions · pinned upstream forwarding |
| GET | `/v1/chat/completions` | chat/completions · pinned upstream forwarding |
| PATCH | `/v1/chat/completions` | chat/completions · pinned upstream forwarding |
| POST | `/v1/chat/completions` | Chat completions (SSE streaming) |
| DELETE | `/v1/chat/completions/{resource_path}` | chat/completions · pinned upstream forwarding |
| GET | `/v1/chat/completions/{resource_path}` | chat/completions · pinned upstream forwarding |
| PATCH | `/v1/chat/completions/{resource_path}` | chat/completions · pinned upstream forwarding |
| POST | `/v1/chat/completions/{resource_path}` | chat/completions · pinned upstream forwarding |
| POST | `/v1/completions` | Text completions |
| DELETE | `/v1/containers` | containers · pinned upstream forwarding |
| GET | `/v1/containers` | containers · pinned upstream forwarding |
| PATCH | `/v1/containers` | containers · pinned upstream forwarding |
| POST | `/v1/containers` | containers · pinned upstream forwarding |
| DELETE | `/v1/containers/{resource_path}` | containers · pinned upstream forwarding |
| GET | `/v1/containers/{resource_path}` | containers · pinned upstream forwarding |
| PATCH | `/v1/containers/{resource_path}` | containers · pinned upstream forwarding |
| POST | `/v1/containers/{resource_path}` | containers · pinned upstream forwarding |
| DELETE | `/v1/conversations` | conversations · pinned upstream forwarding |
| GET | `/v1/conversations` | conversations · pinned upstream forwarding |
| PATCH | `/v1/conversations` | conversations · pinned upstream forwarding |
| POST | `/v1/conversations` | conversations · pinned upstream forwarding |
| DELETE | `/v1/conversations/{resource_path}` | conversations · pinned upstream forwarding |
| GET | `/v1/conversations/{resource_path}` | conversations · pinned upstream forwarding |
| PATCH | `/v1/conversations/{resource_path}` | conversations · pinned upstream forwarding |
| POST | `/v1/conversations/{resource_path}` | conversations · pinned upstream forwarding |
| POST | `/v1/embeddings` | Text embeddings |
| DELETE | `/v1/files` | files · pinned upstream forwarding |
| GET | `/v1/files` | files · pinned upstream forwarding |
| PATCH | `/v1/files` | files · pinned upstream forwarding |
| POST | `/v1/files` | files · pinned upstream forwarding |
| DELETE | `/v1/files/{resource_path}` | files · pinned upstream forwarding |
| GET | `/v1/files/{resource_path}` | files · pinned upstream forwarding |
| PATCH | `/v1/files/{resource_path}` | files · pinned upstream forwarding |
| POST | `/v1/files/{resource_path}` | files · pinned upstream forwarding |
| DELETE | `/v1/fine_tuning` | fine_tuning · pinned upstream forwarding |
| GET | `/v1/fine_tuning` | fine_tuning · pinned upstream forwarding |
| PATCH | `/v1/fine_tuning` | fine_tuning · pinned upstream forwarding |
| POST | `/v1/fine_tuning` | fine_tuning · pinned upstream forwarding |
| DELETE | `/v1/fine_tuning/{resource_path}` | fine_tuning · pinned upstream forwarding |
| GET | `/v1/fine_tuning/{resource_path}` | fine_tuning · pinned upstream forwarding |
| PATCH | `/v1/fine_tuning/{resource_path}` | fine_tuning · pinned upstream forwarding |
| POST | `/v1/fine_tuning/{resource_path}` | fine_tuning · pinned upstream forwarding |
| DELETE | `/v1/images` | images · pinned upstream forwarding |
| GET | `/v1/images` | images · pinned upstream forwarding |
| PATCH | `/v1/images` | images · pinned upstream forwarding |
| POST | `/v1/images` | images · pinned upstream forwarding |
| POST | `/v1/images/edits` | Image editing |
| POST | `/v1/images/generations` | Image generation |
| POST | `/v1/images/variations` | Image variations |
| DELETE | `/v1/images/{resource_path}` | images · pinned upstream forwarding |
| GET | `/v1/images/{resource_path}` | images · pinned upstream forwarding |
| PATCH | `/v1/images/{resource_path}` | images · pinned upstream forwarding |
| POST | `/v1/images/{resource_path}` | images · pinned upstream forwarding |
| DELETE | `/v1/messages` | messages · pinned upstream forwarding |
| GET | `/v1/messages` | messages · pinned upstream forwarding |
| PATCH | `/v1/messages` | messages · pinned upstream forwarding |
| POST | `/v1/messages` | Anthropic Messages |
| DELETE | `/v1/messages/{resource_path}` | messages · pinned upstream forwarding |
| GET | `/v1/messages/{resource_path}` | messages · pinned upstream forwarding |
| PATCH | `/v1/messages/{resource_path}` | messages · pinned upstream forwarding |
| POST | `/v1/messages/{resource_path}` | messages · pinned upstream forwarding |
| POST | `/v1/ml/predictions` | ML Server image inference extension |
| POST | `/v1/ml/video/structure` | ML Server video structure task |
| GET | `/v1/ml/video/structure/tasks/{task_id}` | Query an ML Server video structure task |
| DELETE | `/v1/models` | models · pinned upstream forwarding |
| GET | `/v1/models` | Model list |
| PATCH | `/v1/models` | models · pinned upstream forwarding |
| POST | `/v1/models` | models · pinned upstream forwarding |
| DELETE | `/v1/models/{resource_path}` | models · pinned upstream forwarding |
| GET | `/v1/models/{resource_path}` | models · pinned upstream forwarding |
| PATCH | `/v1/models/{resource_path}` | models · pinned upstream forwarding |
| POST | `/v1/models/{resource_path}` | models · pinned upstream forwarding |
| POST | `/v1/moderations` | Content moderation |
| DELETE | `/v1/realtime` | realtime · pinned upstream forwarding |
| GET | `/v1/realtime` | realtime · pinned upstream forwarding |
| PATCH | `/v1/realtime` | realtime · pinned upstream forwarding |
| POST | `/v1/realtime` | realtime · pinned upstream forwarding |
| DELETE | `/v1/realtime/{resource_path}` | realtime · pinned upstream forwarding |
| GET | `/v1/realtime/{resource_path}` | realtime · pinned upstream forwarding |
| PATCH | `/v1/realtime/{resource_path}` | realtime · pinned upstream forwarding |
| POST | `/v1/realtime/{resource_path}` | realtime · pinned upstream forwarding |
| POST | `/v1/rerank` | Reranking (compatible extension, not an OpenAI standard) |
| DELETE | `/v1/responses` | responses · pinned upstream forwarding |
| GET | `/v1/responses` | responses · pinned upstream forwarding |
| PATCH | `/v1/responses` | responses · pinned upstream forwarding |
| POST | `/v1/responses` | Responses multimodal output |
| POST | `/v1/responses/compact` | Responses context compaction |
| DELETE | `/v1/responses/{resource_path}` | responses · pinned upstream forwarding |
| GET | `/v1/responses/{resource_path}` | responses · pinned upstream forwarding |
| PATCH | `/v1/responses/{resource_path}` | responses · pinned upstream forwarding |
| POST | `/v1/responses/{resource_path}` | responses · pinned upstream forwarding |
| DELETE | `/v1/skills` | skills · pinned upstream forwarding |
| GET | `/v1/skills` | skills · pinned upstream forwarding |
| PATCH | `/v1/skills` | skills · pinned upstream forwarding |
| POST | `/v1/skills` | skills · pinned upstream forwarding |
| DELETE | `/v1/skills/{resource_path}` | skills · pinned upstream forwarding |
| GET | `/v1/skills/{resource_path}` | skills · pinned upstream forwarding |
| PATCH | `/v1/skills/{resource_path}` | skills · pinned upstream forwarding |
| POST | `/v1/skills/{resource_path}` | skills · pinned upstream forwarding |
| DELETE | `/v1/threads` | threads · pinned upstream forwarding |
| GET | `/v1/threads` | threads · pinned upstream forwarding |
| PATCH | `/v1/threads` | threads · pinned upstream forwarding |
| POST | `/v1/threads` | threads · pinned upstream forwarding |
| DELETE | `/v1/threads/{resource_path}` | threads · pinned upstream forwarding |
| GET | `/v1/threads/{resource_path}` | threads · pinned upstream forwarding |
| PATCH | `/v1/threads/{resource_path}` | threads · pinned upstream forwarding |
| POST | `/v1/threads/{resource_path}` | threads · pinned upstream forwarding |
| DELETE | `/v1/uploads` | uploads · pinned upstream forwarding |
| GET | `/v1/uploads` | uploads · pinned upstream forwarding |
| PATCH | `/v1/uploads` | uploads · pinned upstream forwarding |
| POST | `/v1/uploads` | uploads · pinned upstream forwarding |
| DELETE | `/v1/uploads/{resource_path}` | uploads · pinned upstream forwarding |
| GET | `/v1/uploads/{resource_path}` | uploads · pinned upstream forwarding |
| PATCH | `/v1/uploads/{resource_path}` | uploads · pinned upstream forwarding |
| POST | `/v1/uploads/{resource_path}` | uploads · pinned upstream forwarding |
| DELETE | `/v1/vector_stores` | vector_stores · pinned upstream forwarding |
| GET | `/v1/vector_stores` | vector_stores · pinned upstream forwarding |
| PATCH | `/v1/vector_stores` | vector_stores · pinned upstream forwarding |
| POST | `/v1/vector_stores` | vector_stores · pinned upstream forwarding |
| DELETE | `/v1/vector_stores/{resource_path}` | vector_stores · pinned upstream forwarding |
| GET | `/v1/vector_stores/{resource_path}` | vector_stores · pinned upstream forwarding |
| PATCH | `/v1/vector_stores/{resource_path}` | vector_stores · pinned upstream forwarding |
| POST | `/v1/vector_stores/{resource_path}` | vector_stores · pinned upstream forwarding |
| DELETE | `/v1/videos` | videos · pinned upstream forwarding |
| GET | `/v1/videos` | videos · pinned upstream forwarding |
| PATCH | `/v1/videos` | videos · pinned upstream forwarding |
| POST | `/v1/videos` | videos · pinned upstream forwarding |
| POST | `/v1/videos/generations` | Video generation |
| DELETE | `/v1/videos/{resource_path}` | videos · pinned upstream forwarding |
| GET | `/v1/videos/{resource_path}` | videos · pinned upstream forwarding |
| PATCH | `/v1/videos/{resource_path}` | videos · pinned upstream forwarding |
| POST | `/v1/videos/{resource_path}` | videos · pinned upstream forwarding |
| GET | `/readyz` | Model catalog readiness |
| GET | `/api/v1/inference-queue` | Inference waiting queue |
| DELETE | `/api/v1/inference-queue/{id}` | Cancel waiting inference |
| GET | `/api/v1/model-residency` | Model residency and unloading policy |
| PUT | `/api/v1/model-residency` | Set idle retention duration |
| GET | `/api/v1/model-lifecycle` | Weights, services, routes and scheduler linkage |
| POST | `/v1/decisions` | OpenAI Decisions |
| POST | `/v1/systemone` | Jev / System One typed decisions |
| GET | `/api/v1/auto-routing` | Auto configuration |
| PUT | `/api/v1/auto-routing` | Set Auto routing |
| POST | `/api/v1/auto-routing/test` | Test Auto routing |
| GET | `/api/v1/auto-routing/candidates` | Auto candidate catalog |
| GET | `/api/v1/provider-catalog` | Models.dev provider catalog |
| GET | `/api/v1/provider-catalog/{provider}` | Models.dev provider catalog |
| GET | `/api/v1/api-keys` | My API keys |
| POST | `/api/v1/api-keys` | Create a personal API key |
| DELETE | `/api/v1/api-keys/{id}` | Revoke an API key |
| PUT | `/api/v1/models/access-key` | Set, rotate or revoke a model access key |
| PUT | `/api/v1/model-routing` | Set per-model direct admission |


### Select the V-Voice execution node through Scheduler

Use gateway base `/api/com.ictrek.v-scheduler` on the VOS origin, or `http://v-scheduler:8080` on the container network. Send the current user's `Authorization: Bearer <VOS token>` on both calls.

- `GET /api/v1/voice/compute/placements` returns `items[]`. Each entry has string fields `deployment_id`, `model_id`, `executor_id`, `node_id`, `profile`, and `task_type`. Supported here are `sensevoice-int8` and `voice.transcribe`. An empty array means no callable remote deployment.
- `POST /api/v1/voice/compute/transcriptions` accepts multipart `deployment_id`, `executor_id`, `file` and optional `language`. Audio accepts WAV, FLAC, MP3, OGG or M4A up to 20 MiB, subject to measured node duration and sample-rate limits. Returns `task_id`, actual `node_id`, `executor_id`, `deployment_id` and `transcription`. Disconnect or timeout requests cancellation. Success verifies both executor and node.
- 401 requires sign-in. For 403 check credential type, 409 refresh the placement list, 413 shorten audio, 415 check multipart content type, 422 check form and format, 429 wait for capacity, 502 check execution evidence, and 503/504 check V-Voice and the target.


## Controller — base http://v-scheduler:38120/api/v1

| Method | Path | Operation |
| --- | --- | --- |
| GET | `/setup` | Read database setup status |
| POST | `/setup` | Initialize or resume database setup |
| GET | `/discovery` | Discover capabilities |
| GET | `/openapi.json` | Read API specification |
| GET | `/executors` | Available executors |
| POST | `/tasks` | Submit a task |
| GET | `/tasks` | List tasks |
| GET | `/tasks/{id}` | Get task details |
| DELETE | `/tasks/{id}` | Delete task record |
| POST | `/tasks/{id}/cancel` | Cancel task |
| POST | `/tasks/{id}/retry` | Retry task manually |
| GET | `/tasks/{id}/attempts` | Attempt history |
| GET | `/events` | Incremental events |
| GET | `/nodes` | Nodes and placements |
| POST | `/nodes/{id}/drain` | Drain a node |
| GET | `/reservations` | Unreleased reservations |
| POST | `/permits` | Acquire online permit |
| GET | `/permits` | List scoped permit history |
| POST | `/permits/{id}/verify` | Claim or verify a bound backend execution permit |
| POST | `/permits/{id}/renew` | Renew online permit |
| POST | `/permits/{id}/release` | Release online permit |
| POST | `/permits/{id}/confirm-stopped` | Confirm stopped execution |
| GET | `/workers/{id}/resources` | Read one node's resource snapshot |
| POST | `/workers/{id}/heartbeat` | Worker heartbeat |
| POST | `/workers/{id}/commands/claim` | Claim execution commands |
| POST | `/attempts/{id}/renew` | Renew execution lease |
| POST | `/attempts/{id}/report` | Report execution status |
| POST | `/permits/{id}/delegate` | Transfer asynchronous ownership |
| POST | `/delegations/verify` | Acquire linked permit |
| GET | `/statistics` | Operational statistics |
| GET | `/tasks/{id}/events` | Task status timeline |
| GET | `/management` | Read node management |
| GET | `/model-budgets` | List built-in model budgets |
| POST | `/model-budgets/calibrate` | Calibrate or directly pass a built-in model budget |
| POST | `/model-budgets/restore` | Restore the automatic built-in model budget |

Calibrated Ollama chat models accept either max_completion_tokens or max_tokens. Both use the same output budget. Sending both or exceeding the budget returns HTTP 422.
| POST | `/enrollments` | Create enrollment invitation |
| POST | `/enrollments/{id}/revoke` | Revoke enrollment invitation |
| POST | `/workers/register` | Register external worker |
| POST | `/nodes/{id}/approve` | Approve node and budget |
| POST | `/nodes/{id}` | Update node budget |
| POST | `/nodes/{id}/revoke` | Revoke external node |
| POST | `/workers/{id}/executors` | Propose executors |
| POST | `/executors/{id}` | Approve or disable executor |
| POST | `/service-identities` | Create scoped service identity |
| POST | `/service-identities/{id}/revoke` | Revoke scoped service identity |
| POST | `/node-sources/modelinfer/{id}` | Save VOS App node budget plan |
| POST | `/node-sources/modelinfer/{id}/control` | Reserved VOS App remote control contract |
| POST | `/inference-waiters` | Internal bounded admission priority hints |
| POST | `/permits/{id}/reuse-resident` | Rotate a reserved built-in resident execution proof |
| POST | `/permits/inspect` | Inspect current binding and execution-node eligibility without reserving resources |
| GET | `/integrations` | Application integration status |
| POST | `/integrations` | Register application lifecycle |
| DELETE | `/integrations` | Unregister idle application lifecycle |
| POST | `/integrations/heartbeat` | Application heartbeat and stop commands |
| POST | `/permits/{id}/stop` | Request model execution stop |
| POST | `/permits/{id}/stopped` | Confirm native exit and unloading |
| POST | `/permits/{id}/park-resident` | Park an owned Ollama model after native compute is confirmed idle |
| POST | `/permits/wait` | Wait for native inference admission without starting inference |
| POST | `/integrations/executions` | start_controlled_execution |


## Weights — base http://v-scheduler:6005

| Method | Path | Operation |
| --- | --- | --- |
| GET | `/api/v1/models` | List local models; status=ready / all / pulling / failed / deleting |
| DELETE | `/api/v1/models` | Safely delete an unreferenced model; model_id query |
| POST | `/api/v1/models/pull` | Download full model, exact selected files or append files |
| POST | `/api/v1/models/update` | Update installed model; preserve old snapshot on failure |
| POST | `/api/v1/models/check-update` | Check one model version |
| POST | `/api/v1/models/check-updates` | Check all installed model versions |
| POST | `/api/v1/models/sync` | Scan shared model storage |
| POST | `/api/v1/models/cleanup` | Clean inactive download staging |
| GET | `/api/v1/models/repository-files` | List remote HF/MS repository files without downloading weights |
| GET | `/api/v1/models/files` | List actual files in the current local snapshot |
| POST | `/api/v1/models/import-archive` | Import zip/tar archive with multipart form |
| GET | `/api/v1/tasks` | Latest download task per model |
| GET | `/api/v1/tasks/detail/{id}` | Download task progress, speed, ETA and failure |
| DELETE | `/api/v1/tasks/{id}` | Delete task record without deleting model |
| POST | `/api/v1/tasks/{id}/cancel` | Cancel owned download and restore old model |
| POST | `/api/v1/tasks/{id}/retry` | Retry failed download with original file selection |
| GET | `/api/v1/aliases` | List model aliases |
| POST | `/api/v1/aliases` | Create model alias |
| DELETE | `/api/v1/aliases/{id}` | Delete model alias |
| GET | `/api/v1/containers` | List model container references |
| POST | `/api/v1/containers/bind` | Declare container model reference |
| DELETE | `/api/v1/containers/unbind` | Remove container reference |
| GET | `/api/v1/inference-services` | List external inference services; include_builtin optional |
| POST | `/api/v1/inference-services/register` | Register Ollama/OpenAI/custom management contract |
| GET | `/api/v1/inference-services/{id}` | Inspect service health, models, live metrics and slots |
| DELETE | `/api/v1/inference-services/{id}` | Delete service registration |
| POST | `/api/v1/inference-services/{id}/models/start` | Start model and confirm running state |
| POST | `/api/v1/inference-services/{id}/models/stop` | Stop model and confirm stopped state |
| GET | `/api/v1/ollama/runtime` | Inspect three builtin Ollama instances |
| POST | `/api/v1/ollama/runtime/start` | Load model in qa/embedding/rerank instance |
| POST | `/api/v1/ollama/runtime/stop` | Unload model |
| GET | `/api/v1/integration` | Configured internal endpoints and host port mappings |
| GET | `/api/v1/version` | Installed VOS app version, profile and every service image/tag |

## Model domains and per-step Auto routing

See [Model domains](model-domains.md#model-domains) for complete UI workflows, fields, permissions, responses, errors and examples. UI and API share one reusable domain catalog. Auto domains restrict specialist candidates and optionally allow General fallback. Each fresh step reranks by domain, complexity and existing capability/resource constraints. Unfinished tool turns retain their model and require the same session ID.

| Method | Path | Purpose |
| --- | --- | --- |
| GET | `/api/v1/model-domains` | Read built-in/custom categories; returns domains array |
| POST | `/api/v1/model-domains` | VOS user creates a shared category; duplicates reuse the existing ID |
| PATCH | `/api/v1/models/domains` | Atomically replace domains of 1–200 models; administrators may include auto/auto |

Single-model changes use domains in PATCH `/api/v1/models`. Registration accepts top-level domain defaults and models[].domains overrides. GET/PUT `/api/v1/auto-routing` also configures Auto domains using the latest revision. POST `/api/v1/auto-routing/test` exposes this step’s classification and selection reasons. Omission preserves stored domains, [] resets General, and unknown IDs/null are rejected. The linked guide details custom category IDs, batch atomicity, classifier confidence fallback and tool-session boundaries.

| Method | Path | Purpose |
| --- | --- | --- |
| GET | `/api/v1/model-speed` | [Model speed trends: generation speed, first-token wait and per-call data](model-speed.md) |

### POST /v1/responses

Chat conversion accepts omitted include, null, an empty array, or an array containing only reasoning.encrypted_content. Converted responses have no encrypted reasoning items. Other selectors and invalid shapes return 400 INVALID_REQUEST. Use a native Responses upstream for encrypted reasoning context.

### POST /v1/chat/completions and POST /v1/messages

As a V-Scheduler extension, include is optional. It accepts null, an empty array, or an array containing only reasoning.encrypted_content. The gateway removes it before dispatch and returns no Responses reasoning items. Other selectors and invalid shapes return 400 INVALID_REQUEST.

### Model capabilities and direct routing

In Models and upstreams → Add a single model, enter its model ID and set the model type, capabilities and endpoints. For an upstream import, set these on each detected model. To add via API, POST /api/v1/upstreams with a models array. Each item has id and optional kind, capabilities, endpoints and metadata_override. For manual or registered models, use Model settings → Edit metadata or PATCH /api/v1/models with model and upstream_id from the catalog. Only the upstream owner or an administrator can edit. kind is chat, embedding or unknown. capabilities and endpoints are arrays of strings. Omitted declarations use detection or protocol defaults. Registered overrides survive re-registration. Set metadata_override=false to restore the latest registration metadata immediately. A registered model inherits upstream visibility. Administrators can open Routing from any model with upstream direct routing, clear Direct routing and save. PUT /api/v1/upstreams/{id}/routing with direct=false affects all models in that upstream. Use PUT /api/v1/model-routing for per-model direct routing.

### Remote VOS browser session

The app establishes or restores a session with same-origin HTTPS POST `/api/com.ictrek.v-scheduler/api/v1/browser-session` under the current VOS device path. The JSON body includes the device path `prefix` and the current VOS user `subject`. The first authorization submits VOS's callback `code` and PKCE `code_verifier`. Subsequent requests restore the session using the app's HttpOnly cookie. The response provides a short-lived `access_token` and remaining `expires_in` seconds. The application session is available across tabs in the same browser. HTTP 401 means app authorization is required, 403 means the request is cross-origin or lacks HTTPS, and 503 means VOS authorization is temporarily unavailable. Service API callers continue to use bearer tokens.


## Reference-image approval in automatic binding

Scheduler automatic binding sends reference-image approval: models with reference_allowed=true in matching calibrations enter the sorted reference_models array. Omitted or false means no approval; non-boolean values produce invalid reference approval. Asynchronous bindings always include the array; synchronous bindings omit it. This service-to-service field does not change task, permit or remote registration APIs. The receiving application must support it to use reference images. Check integration and budgets in Node management → Unified application integration; read the contract in API documentation → Application integration.

## Node order by inference stage

In Inference deployments → Deployments, create a deployment or edit a stopped one. Select a card version, open Advanced settings → Node order by stage, choose All nodes in parallel for pre-start, save and start. Check Details → Runs and steps for per-node logs. Use card restores the default for a stage. Only declared scripts appear. If controls are missing, check the card and scheduler support.

Use parallel when nodes split weights independently and write separate files. Parallel dispatch overlaps scripts within one stage without guaranteeing identical start times. The stage waits for all nodes. During startup only failed nodes retry once. Persistent failure aborts startup. Stop records failures and continues cleanup. Health probes aggregate results. Existing timeouts apply. Keep serial order when workers depend on head output or writers share a file.

Card manifest example

```yaml
lifecycle-order:
  pre-start: parallel
  start: worker-first-reverse
```

VOS administrators use Authorization: Bearer <VOS_TOKEN>. VOS base /api/com.ictrek.v-scheduler/scheduler/api/v1 or gateway base /scheduler/api/v1. Replace {id} with the deployment ID. Add lifecycle_order to the usual POST creation body. PUT edits a stopped or failed deployment unless stopping. Content-Type: application/json.

POST /inference/runtime/deployments · PUT /inference/runtime/deployments/{id} · GET /inference/runtime/deployments · GET /inference/runtime/deployments/{id}

Optional lifecycle_order maps stage names to strings. Deployment overrides take precedence over top-level card lifecycle-order, then head-first (head then configured workers). worker-first and worker-first-reverse run workers by ascending or descending rank, respectively, then the head. parallel includes head and workers. Undeclared stages do not run. Omit on creation to inherit. On PUT omit or pass null to preserve, send an object to replace all overrides or {} to clear.

init-env, fetch-data, pre-start, start, wait-ready, health-probe, pre-stop, stop, cleanup-data, teardown-env

PUT request example

```json
{"lifecycle_order":{"pre-start":"parallel"}}
```

HTTP 200 with code=0 indicates success. Creation, update and detail return only overrides in data.lifecycle_order. Lists use data.data[].lifecycle_order. Check code and msg even on HTTP 200. Correct an invalid stage or order for 20725. Wait for an editable state for 20720. Wrong JSON field types can return HTTP 422. Saving does not start scripts.

## SSH session lifecycle

Test the SSH connection under Inference Deployment → Node Monitoring. Script uploads reuse one connection for permission checks, staging, installation and cleanup. The node manager releases dedicated sessions when log streaming is cancelled or forwarding ends. After a disconnect, test connectivity before retrying the failed operation. API paths, permissions and parameters are unchanged.

## Image Studio SSH Agent

The scheduler invites, starts and approves one shared compute Agent per Image Studio SSH target. Check compute_agent with GET /backend-deployments/{id}. Register models when the backend is running and the Agent is ready. On 409 BACKEND_EXECUTOR_TARGET_NOT_READY retain the verified transfer_id and retry when ready. Manual invitations require administrator approval. Revocation blocks automatic reapproval.

Deployment list and detail responses include nullable compute_agent with node_id, source (auto or manual), state and nullable last_error. States are deploying (starting), waiting (enrolling), pending (manual approval), approved (waiting for a valid heartbeat), ready (dispatchable) and failed (inspect last_error). Administrators can inspect the latest 100 automatic records including target_id, retry_at and updated_at in GET /management under compute_agents.

## Alibaba Cloud Token Plan image generation and editing

qwen-image-3.0-pro · wan2.7-image · wan2.7-image-pro · qwen-image-2.0 · qwen-image-2.0-pro

Under Models and upstreams add a cloud upstream, select native provider Qwen Token Plan CN, keep its default URL and enter the plan key. For an existing upstream refresh the catalog, select image models and save. Copy the exact model name from the invocation examples. Catalog entries do not guarantee plan access.

Use a mainland China Token Plan key. Testing an image model generates one image and consumes quota. Qwen Image 2.0 requires Team.

Use a gateway Bearer key with model access. Store the plan key only on the upstream. Both calls require model and a nonempty prompt. Edits accept image or images as HTTP(S) URLs, image data URIs or arrays, or repeated multipart/form-data image or image[] files. The request limit is 32 MiB.

Optional size accepts 1024x1024, 1024*1024 or auto. Put optional n, seed, watermark, prompt_extend and negative_prompt in parameters or at the top level. Top-level values win. Model defaults apply when omitted. Download temporary data[].url results promptly. Only synchronous URL output is supported, without streaming or masks.

For 400 check prompt, references and parameters. For 401/403 check gateway permissions and plan access. Reduce file size for 413 and wait for quota for 429. Check the upstream result before retrying 502/504 to avoid duplicate charges.

Open Inference deployment → Node monitoring → node details. Change the time range to see latest samples and trends. Match disks and interfaces by line and dot color. Scroll inside the legend to see additional mounts and readings. Each chart scales independently over the sampled interval. Monitoring APIs are unchanged.

```http
POST /v1/images/generations
{"model":"UPSTREAM/qwen-image-3.0-pro","prompt":"A mountain at sunrise","size":"1024x1024","n":1}
POST /v1/images/edits
{"model":"UPSTREAM/wan2.7-image","prompt":"Change the sky to sunset","image":"https://example.org/input.png"}
```

[Token Plan](https://docs.bailian.console.aliyun.com/zh/model-studio/token-plan-image-generation)

## TensorFold / SGLang

Inference Deployments → Deployments → Deployment details → Inference metrics. Expose /metrics on the head server port. Start SGLang with --enable-metrics. Running deployments with unknown engines are probed again automatically. Select a time range for queues, throughput and cumulative tokens. Counters include direct traffic and reset on engine restart. TensorFold also shows context, session table and five-minute mean time to first token, queue, prefill and decode times. Idle windows have no mean. SGLang percentiles require histogram buckets. When TensorFold /metrics returns 401 or 403, the controller retries with the deployment API key. Direct samples are stored every minute by default for seven days. If Prometheus is unavailable, the chart uses direct samples and active can indicate a successful direct read. Throughput requires two samples. Check the head node port and deployment key if no samples appear. API paths and permissions are unchanged. Select Parameter details at the top right of a deployment to inspect saved card parameters, extra environment variables and execution order by name and value. Sensitive values are masked. This read-only view uses configs, extra_env and lifecycle_order from GET /inference/runtime/deployments/{id}. Defaults set internally by the process are excluded.

Models & providers → Speed trends measures gateway streams. Registered and discovered deployments default to stream_options.include_usage=true for streaming chat and text completions. Explicit false is respected. Usage comes from response usage. Speed equals output tokens minus one divided by seconds between first and last output. Missing usage or insufficient output leaves speed blank. Direct requests do not count toward personal usage.

Administrators use the VOS base /api/com.ictrek.v-scheduler/scheduler/api/v1 or direct /scheduler/api/v1 with Authorization: Bearer and a VOS token. GET /inference/runtime/deployments/{id}/metrics?range=15m takes a deployment ID and no body. Choose range 15m, 1h (default), 6h, 24h, 7d or custom with Unix seconds start and end in ascending order. Positive integer step defaults to the interval in seconds divided by 300, rounded down with a 15-second minimum. JSON data includes deployment_id, engine (tensorfold, sglang, vllm, comfyui, unknown or empty), engine_version, supported, active, instance, last_sample (Unix seconds), range, start, end, step and groups. Each group provides key, name, unit, source, category and series with labels and points of [Unix seconds, value]. Missing sample or target yields null last_sample or instance respectively. History remains visible with active=false. Unsupported engines return empty groups. For 20736 check Prometheus connectivity and scrape targets.

## 内网冷启动 / Offline startup

Inference Deployments → Deployments. Before restarting offline, ensure VOS, the database, Temporal, nodes, images and weights are available locally. After node initialization the scheduler contacts VOS directly to check legacy ModelInfer ownership. It retries failed checks and never takes over a running legacy service.

If session recovery persists, compare the VOS host and computer clocks. On isolated networks use local NTP and check the hardware clock. After correcting time, sign back in to VOS and retry the connection. Check deployment status before restarting a model after an authentication failure.

Admin GET /inference/runtime/health with Authorization: Bearer <VOS token>, no parameters or body. Prefix /api/com.ictrek.v-scheduler/scheduler/api/v1 on VOS or /scheduler/api/v1 directly. HTTP 200 JSON data includes booleans enabled and ready. When both are true, phase is ready and version is a string or null. When both are false, phase is disabled, waiting_nodes (node initialization), waiting_vos (VOS check failed), legacy_owner (legacy app owns deployments), waiting_takeover (legacy stopped, import or enable takeover) or retrying (restart pending). Sign in again on 401, check admin permissions on 403 and retry on 503 INFERENCE_RUNTIME_UNAVAILABLE while health checks fail.

## 部署参数与指标 / Deployment parameters and metrics

Inference deployments → Deployments → Edit → Model card parameters. Edit numbers and text by field name. Switches appear together at the end. Insert or delete digits at the cursor. Review and save, or close the dialog to discard changes.

Under deployment details → Inference metrics, choose a range and click Sample history to freeze a snapshot. Check column headers and select Start and End by local time to redraw charts. Reset selection shows all. Back to live resumes updates. Availability depends on monitoring retention. vLLM and SGLang latency percentiles use the five minutes preceding each point. The range sets the chart span. Latency can remain visible while idle. Check running requests for concurrency. A dash marks a missing latest value and gaps interrupt the history line.

Card layout and metric display are UI changes only. Deployment configuration and metrics APIs are unchanged. Use start, end and step to locate the final evaluation point. Missing or null values do not mean zero. When active is false, treat the data as historical.

## Import images from an SSH node

`/api/com.ictrek.v-scheduler/scheduler/api/v1/image-hub/runtime` · `Authorization: Bearer <VOS_TOKEN>`

In Image registry → Source images, select the primary or an SSH node registered under Inference deployments → Node monitoring. Search for a tagged image and select Import. Confirm Import update for changed tags. Identical or protected tags cannot be overwritten. Local inventory requires host access and host PID mode. Remote import requires the embedded inference service, SSH and Docker administration privileges. Allow space for one temporary archive on the primary. It is removed when the task ends.

VOS admin only. GET /registry/image-sources takes no parameters and returns SSH nodes in data (id, name, host, status are strings). GET /registry/host-images accepts optional query node_id (26-character ID, omit for local). data contains enabled (boolean) and items (array). POST /registry/host-images/import as JSON with the same reference (tagged name), id (sha256 image ID), registry_id (registry config digest, omit or null for a new tag) and node_id (omit for local). size is in bytes. Only new and updated states are importable. current and protected are read-only. Returns data.task_id. GET /tasks/{id} for progress or POST /tasks/{id}/cancel to stop. No overall deadline for remote imports. SSH stops after 300 seconds without output. No automatic retry. On HTTP 200 check code. 0 means success, 20801 requires a refreshed selection and 20806 calls for checking SSH, sudo, Docker and primary disk space.

In Image registry → Access guide, enter the image name and tag. For a loopback registry, use the SSH tunnel command on other machines. SSH login to the primary with TCP forwarding is required. Set export IH_SSH_TARGET=user@host to override the login. Select Primary host when running locally. image-hub.sh list lists local Docker images.

`POST /registry/host-images/import` · `{"node_id":"<node_id>","reference":"alpine:latest","id":"sha256:<digest>","registry_id":null}`

Node management supports both VOS cluster discovery paths. Without a configured external inventory, a 404 from the platform cluster status endpoint switches read-only discovery to the embedded cluster manager without forwarding user credentials. If disabled or unreachable, inventory remains unavailable and SSH registration still works. Permission failures never trigger fallback. GET /nodes retains its administrator requirement and request and response formats.

## Personal keys and node monitoring on current VOS

Open API Key in the top bar, create a personal key and save the one-time secret. Use Bearer authentication with GET /v1/models to find available models. Existing keys need no replacement. Manage keys through a signed-in VOS session. Revocation invalidates the key. Local device metrics require platform:monitor:read. If the app has an explicit permission override, add this read permission to the existing grants.

GET and POST /api/v1/api-keys and DELETE /api/v1/api-keys/{id} retain their request and response formats. When VOS denies user listing, the gateway pages through /v1000/user/selector to verify an active, non-deleted account by ID. This path grants no administrator privileges and cannot establish the administrator role required for dedicated Auto keys. Missing owners and revoked keys return 401. An unavailable identity service returns 503. Personal keys require no user management permission.

## Choose a deployment image from the same column

Open Inference deployments, create a deployment or edit a stopped one. Select the card version, execution nodes and head node, then edit card parameters. Under Advanced settings → Weight, image and environment overrides, select Find image versions in the same column. Check weights and architecture before saving. Changes apply only to the deployment. Matching default image parameters follow the selection. Manual edits are retained. Offline, enter image overrides as JSON.

GET /api/com.ictrek.v-scheduler/scheduler/api/v1/inference/images/catalog uses a VOS Bearer token and takes no parameters. Each data.items[] entry adds versions, an array of distinct full image references from valid dates in its column. The list still shows the newest date’s tags per column. Only exact, unambiguous original references offer alternatives in the same column. Missing, ambiguous or unavailable data never triggers substitution. Looking up versions does not pull images. Saving uses the existing images_override and configs fields. Check that older versions are available to the target nodes.

## Session recovery in Inference deployments

Keep the page open while VOS restores your session. Returning to the tab or reconnecting the network prompts another connection check. The deployment list and details resume updating while the form, expanded steps and log reading position stay in place. If sign-in interrupted a save, start or delete action, check the current state before submitting again. If the notice persists, open Diagnostics and review the event and stage.

The 90-day VOS consent option remembers approval for this browser, account and application. Access tokens still expire. After HTTP 401 the browser attempts renewal and retries reads without replaying deployment writes. API routes, permissions, parameters and response formats are unchanged.

Inference deployment needs the VOS app permission `platform:storage:manage` to list volumes and NFS shares. This permission also grants storage management. For error 10002, check the effective app permissions in VOS. Viewing deployments does not modify storage settings. Model invocation APIs are unchanged.

`POST /api/v1/registrations` — Automatic model card registration and manual retries use the app identity and omit the administrator-only scheduler field. Deployment endpoints and model names are unchanged.
