# Provider catalog and runtime

Models.dev supplies the catalog in `models-dev/`. Rust handles DeepSeek API-key chat and Google API-key text and inline-image chat, including provider model discovery. The Google model capabilities and default reasoning settings come from the pinned provider catalog. The pinned pi-ai SDK handles the other provider transports and OAuth in `worker.mjs`.
The private Rust provider adapter validates requests, converts messages and options,
and emits OpenAI JSON or SSE from SDK events. Rust also reads and atomically
persists OAuth refresh results in files with mode `0600`. Rust also validates
provider environment keys before the isolated SDK process applies them.
Other compatible providers reuse the existing gateway proxy protocols.

`catalog.json` and `presets.json` describe the SDK identities and URL defaults.
The browser and provider worker share `presets.json`. The Rust
`sync-provider-catalog` command writes the offline browser catalog to
`frontend/src/gateway/models-dev-providers.json`. Protocol fixtures live under
`tests/`.
