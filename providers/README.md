# Provider catalog and runtime

Models.dev supplies the catalog in `models-dev/`. The pinned pi-ai SDK handles provider transport and OAuth in `worker.mjs`.
The private Rust provider adapter validates requests, converts messages and options,
and emits OpenAI JSON or SSE from SDK events. Rust also reads and atomically
persists OAuth refresh results in files with mode `0600`.
Other compatible providers reuse the existing gateway proxy protocols.

`catalog.json`, `presets.json` and the native frontend selector describe the SDK
identities and URL defaults. `models-dev-providers.js` is generated public catalog
metadata, not an executable provider registry. No SDK is installed from remote
metadata. Protocol fixtures remain under `tests/`.
