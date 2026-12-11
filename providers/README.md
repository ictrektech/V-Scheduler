# Provider catalog and runtime

Models.dev supplies metadata under `models-dev/`. Rust implements the native discovery, authentication, and inference paths under `backend/src/router/provider_runtime/`. The checked-in catalogs retain the model capabilities and options from the pinned pi-ai 1.1.0 catalog. Existing connections still use the `pi` protocol identifier and retain their stored credentials.

Azure uses the configured upstream address unless the upstream credential environment supplies `AZURE_OPENAI_BASE_URL` or `AZURE_OPENAI_RESOURCE_NAME`. Supply the API key in the existing upstream credential field or `AZURE_OPENAI_API_KEY`. Set `AZURE_OPENAI_DEPLOYMENT_NAME_MAP` to comma-separated `model-id=deployment-name` pairs when Azure deployment names differ from catalog IDs. The Responses adapter sends `api-key` and uses `AZURE_OPENAI_API_VERSION` with a default of `v1`. The Azure Chat Completions adapter uses the existing Bearer protocol. The gateway-facing request continues to use the catalog model ID.

The Cloudflare credential environment supplies `CLOUDFLARE_ACCOUNT_ID` and, for AI Gateway, `CLOUDFLARE_GATEWAY_ID`. Supply the key through the upstream credential field or `CLOUDFLARE_API_KEY`. The default account-scoped paths use the Workers AI endpoint for Workers AI, and the `compat`, `openai` or `anthropic` path for the corresponding AI Gateway protocol.


The Rust adapter converts request options and messages and emits OpenAI JSON or SSE. It atomically persists refreshed credentials in files with mode `0600`. Provider fixtures run through `cargo test --locked --manifest-path backend/Cargo.toml`.

`catalog.json` and `presets.json` define native provider identities and endpoint defaults. The Rust `sync-provider-catalog` command updates the browser's offline metadata at `frontend/src/gateway/models-dev-providers.json`.
