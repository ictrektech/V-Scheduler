# Provider catalog and runtime

Models.dev supplies the catalog in `models-dev/`. Rust handles the migrated API-key inference and discovery paths for DeepSeek, Gemini, Mistral, Anthropic-compatible Messages, OpenAI-compatible Chat Completions, and Responses. Catalogs under `backend/src/router/provider_runtime/` preserve the model capabilities and provider-specific options from the pinned SDK. The gateway uses the pinned pi-ai worker for OAuth and protocol paths that still require it.

Azure uses the configured upstream address unless the upstream credential environment supplies `AZURE_OPENAI_BASE_URL` or `AZURE_OPENAI_RESOURCE_NAME`. Supply the API key in the existing upstream credential field or `AZURE_OPENAI_API_KEY`. Set `AZURE_OPENAI_DEPLOYMENT_NAME_MAP` to comma-separated `model-id=deployment-name` pairs when Azure deployment names differ from catalog IDs. The Responses adapter sends `api-key` and uses `AZURE_OPENAI_API_VERSION` with a default of `v1`. The Azure Chat Completions adapter uses the existing Bearer protocol. The gateway-facing request continues to use the catalog model ID.

The Cloudflare credential environment supplies `CLOUDFLARE_ACCOUNT_ID` and, for AI Gateway, `CLOUDFLARE_GATEWAY_ID`. Supply the key through the upstream credential field or `CLOUDFLARE_API_KEY`. The default account-scoped paths use the Workers AI endpoint for Workers AI, and the `compat`, `openai` or `anthropic` path for the corresponding AI Gateway protocol.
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
