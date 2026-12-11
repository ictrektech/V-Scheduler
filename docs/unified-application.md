# Unified model gateway and scheduler

> 接入操作统一参见 [V-Scheduler 统一接入指南](application-integration.md)。本页保留协议或部署参考。

One VOS application, `com.ictrek.v-scheduler`, contains the original V-Router gateway and V-Scheduler controller. The gateway and PGV-backed scheduler run in the controller with its local collector. The primary package runs three containers: the controller, a separate node backend for Model Hub, and one Ollama container with three role-specific processes. A remote deployment starts the node backend and the Ollama container. The administration UI is compiled from Rust to WebAssembly and served by the controller with its static browser bindings. The unified service uses the existing `v-scheduler` Feishu image column; Ollama still uses its original `ollama_server` column and profile-specific images.

## API and feature compatibility

| Caller | Entry point | Owner |
|---|---|---|
| Existing model clients | `http://<host>:22888/v1/*` | Original gateway handlers, protocols, authentication and streaming |
| Gateway management | `http://<host>:22888/api/v1/*` | Original upstream, model, registration, routing and usage interfaces |
| New scheduler clients | `http://<host>:22888/scheduler/api/v1/*` | Controller authentication, tasks, permits, workers and resources |
| VOS unified API | `/api/com.ictrek.v-scheduler` plus the paths above | Gateway public entry point |
| Legacy VOS gateway clients | `/api/com.ictrek.v-router/*` | Compatibility alias in the unified package |
| Existing controller/Agent clients | `http://v-scheduler:38120/api/v1/*` | Retained controller interface |
| Legacy VOS controller clients | `/app/com.ictrek.v-scheduler/api/v1/*` | Retained controller mount |

The model, upstream, registration, routing, protocol bridge, playground, usage, diagnostic and API documentation functionality remains implemented by the Rust router. The package preserves its discovery configuration, intervals, service DNS aliases (`v-router`, `v-router-backend`) with the single primary alias `v-scheduler`; all other names of this container are compatibility aliases and default port `22888`. The existing resource collector, task views and scheduler API documentation remain available in the same navigation. API documentation has one entry with gateway and scheduler categories.

New model callers use `http://v-scheduler:8080/v1` on the Docker network. The primary alias avoids resolving the legacy standalone router when both generations coexist. Existing compatibility aliases remain available; private Scheduler inference credentials must use the unique alias. Existing HybRAG identity handoffs retain their versioned, validated compatibility-origin contract; changing the recommended name does not rewrite an installed private credential or bypass origin validation.

Model callers use the gateway. Local and managed remote model computation requires approved scheduler admission; external cloud providers do not reserve local CPU/GPU. Business applications retain their job records, outputs and executor contracts. Admission calls dispatch to the controller in memory. A temporary PGV outage does not block cloud routing or model management; local computation still requires valid admission. The unified components share a process lifetime, so a process failure restarts all three.

## Gateway data location

1. Record the host directory actually mounted at the old gateway's `/data`, along with its application installation settings, profiles and image digests. Make a protected recovery snapshot and a file hash inventory without printing credentials or request content. Do not guess a storage path from an app ID.
2. Wait for model work to finish and reconcile all active/suspect permits and asynchronous jobs. Uninstall the standalone V-Router with `remove_data=false`. Verify its containers and port binding have gone, and that the recorded data directory still exists. Do not remove that directory.
3. When consolidating an older installation, copy the old gateway state (`state.json`, `scheduler.local.json`, usage files and `scheduler-jobs`) into `${VOS_APP_STORAGE_PATH}/gateway` with the app stopped. Controller configuration and database remain under the existing Scheduler ownership.
4. Install/upgrade V-Scheduler with the corresponding architecture profile. The gateway always bind-mounts `${VOS_APP_STORAGE_PATH}/gateway` at `/gateway-data`; there is no installation setting for an external gateway directory.
5. Verify model/upstream identities and settings, automatic discovery, usage history, pending asynchronous recovery, the original port/API and the prefixed controller API. Compare immutable files or normalized state fields against the inventory; mutable logs may grow and leased discovery records may legitimately refresh. Validate real local and cloud calls, cancellation, streaming and resource release.

Rollback: stop the unified gateway before reinstalling the old Router with its original retained directory and settings. Keep the existing controller version/configuration compatible with any newly recorded tasks and permits; do not restore a stale database over completed work. Never run two writers against the same gateway directory or bind both installations to port `22888`.

Applications that declared a required dependency on `com.ictrek.v-router` must publish compatible package metadata using `com.ictrek.v-scheduler` before consolidation on that node. Existing internal gateway URLs stay valid through the preserved DNS aliases. Dependency requirements are resolved from the current published GitHub Release or App Store catalog during packaging; resolution failure stops packaging.

## Release and acceptance

Build and publish the single `v-scheduler` image for AMD and ARM when any unified backend or frontend changes. Reuse unchanged published Ollama images. Dependency versions are resolved from published releases during packaging.

Acceptance includes every original gateway feature, all automatic discoverers, gateway and controller protocol tests, all six supported profiles, one-navigation UI interactions and locales, ordinary-user access without scheduler-admin rights, retained-volume migration, old API compatibility and real model/resource lifecycle checks. Test installation removes the old Router first while retaining its data. A published package alone does not prove a tested installation or reboot recovery.

On a synchronized Linux build host with Docker, set `SCHEDULER_TEST_RUNTIME` and `SCHEDULER_TEST_PG_IMAGE` to preloaded Scheduler and PostgreSQL images. Set `CARGO_TARGET_DIR` under `~/dev/build/V-Scheduler` and run `cargo test --locked --manifest-path backend/Cargo.toml --test api_contract -- gateway_api_contract_acceptance --exact --ignored`. The test starts the candidate Rust binary with isolated PostgreSQL and synthetic VOS and model endpoints. Set `SCHEDULER_TEST_BINARY` to override the candidate binary. For browser checks of Auto routing, set `SCHEDULER_AUTO_UI_HOLD=1`, read the protected `ui-session.json` in the reported test directory and create `ui-done` there when finished.

For model management acceptance, run `cargo test --locked --manifest-path backend/Cargo.toml --test model_hub_acceptance -- model_hub_acceptance --exact --ignored`. Set `SCHEDULER_TEST_MODEL_HUB_IMAGE` to use a preloaded model management runtime. Verify real model calls and recovery on installed test hosts.

For inference management, run `cargo test --locked --manifest-path backend/Cargo.toml --test inference_management -- inference_management_acceptance --exact --ignored` with the same Scheduler and PostgreSQL image settings. This exercises the real gateway against isolated PostgreSQL and an Ollama fixture. The default run covers queued inference, stop proof, linked deployments and weight updates. Run separately with `SCHEDULER_TEST_RESIDENCY_ONLY=1`, `SCHEDULER_TEST_NATIVE_QUEUE=1` or `SCHEDULER_TEST_MULTI_RESIDENCY=1` to exercise the memory floor, native scheduling priority or simultaneous model residency.

Run `cargo test --locked --manifest-path backend/Cargo.toml --test local_install -- --ignored` on a build host to verify automatic local registration, live CPU and memory reports, and stable worker identity across a restart. Set `SCHEDULER_TEST_PG_IMAGE` to a preloaded PostgreSQL image and, on a GPU host, set `SCHEDULER_EXPECT_GPU` to the expected GPU memory type.

Run `cargo test --locked --manifest-path backend/Cargo.toml --test priority_preemption -- --ignored` to check priority ordering, two-sided preemption consent, verified native stop, and administrator-only resource admission. This uses an isolated PostgreSQL instance and synthetic worker reports on the build host.

Run `cargo test --locked --manifest-path backend/Cargo.toml --test application_binding -- synchronous_application_binding_acceptance --exact --ignored` to verify how an approved synchronous application binds to Scheduler. The synthetic peer checks input limits, direct calls, one gateway permit per inference, credential rotation, and recovery after execution settings change. Set `SCHEDULER_TEST_RUNTIME` to a compatible preloaded Scheduler runtime image.

## Source ownership

Rust gateway: `backend/src/router/`; scheduler: `backend/src/controller.rs` and related modules; model workspace: `backend/src/modelhub/`; Rust UI: `frontend/`. The original Go implementation is retained in Git history; `gateway/docs/` contains protocol and historical verification references.

Publish with `docker/build_image.sh --sheet AMD_with_cuda` on the AMD build host and `--sheet ARM_with_cuda` on the ARM build host. The old `build_gateway_image.sh` command delegates to that unified builder. No separate Router or model-workspace image/container is installed. The controller keeps `v-router`, `v-router-backend`, `v-scheduler-gateway`, `v-scheduler-model-hub` and `v-scheduler-model-hub-backend` aliases and all previous port mappings. `/data` mounts the same installation-selected shared model directory; `/gateway-data` mounts the retained gateway state. Every profile selects its original Ollama image.
