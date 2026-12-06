# Plan addendum: LLM providers for v2

Date: 2026-12-06. Lane: blender-copilot-v2, branch feat/v2.

## TL;DR

- The core has one trait, `LlmProvider`, with three clients: xAI (Grok), Anthropic (Claude) and OpenAI.
- Each key comes only from the environment of the core process: `XAI_API_KEY`, `ANTHROPIC_API_KEY`, `OPENAI_API_KEY`. The addon has no key field. The core does not store, log or print a key. The `Debug` output of each client and key source redacts the key.
- The defaults are fast and cheap: `grok-4.3`, `claude-haiku-5-5` and `gpt-6-luna`. Settings has a provider picker and a model picker. These two choices are not secrets, so the addon preferences save them.
- Each answer shows its provider, model, latency and cost. The panel also shows a total per provider for the Blender session.
- When the chosen provider has no key, the answer names the provider and its variable, with the `setx` command for Windows. The router still answers.

## 1. The trait and the shared types (`crates/copilot-core/src/provider/`)

```rust
pub trait LlmProvider: Send + Sync + fmt::Debug {
    fn id(&self) -> ProviderId;
    fn complete(&self, request: &ChatRequest) -> Result<ChatReply, CoreError>;
}
```

- `ChatRequest { model, system, messages: Vec<ChatMessage { role, content }> }`. The system prompt, the conversation memory and the context JSON stay provider-neutral. `llm::chat_request` builds them once for all providers.
- `ChatReply { text, tokens: TokenCounts }`. The facade (`llm::LlmClient`) splits off the highlight line and prices the tokens.
- `ProviderId` holds the label, the key variable, the default model and the models of the picker.
- `Transport::post_json(url, headers, body)` is the only network call. Tests give a fake transport. No test uses the network.
- Errors: `MissingApiKey(provider)` (no request is sent), `Http { provider, status }`, `Timeout`, `Network`, `BadReply`. Each text names the provider. For 401 it also names the provider's key variable.

## 2. The clients

| Provider | Client | API | Key header | Retention | Default model |
|---|---|---|---|---|---|
| xAI | `ResponsesClient::xai` | `POST https://api.x.ai/v1/responses` | `Authorization: Bearer` | `"store": false` | `grok-4.3` |
| OpenAI | `ResponsesClient::openai` | `POST https://api.openai.com/v1/responses` | `Authorization: Bearer` | `"store": false` | `gpt-6-luna` |
| Anthropic | `AnthropicClient` | `POST https://api.anthropic.com/v1/messages`, `anthropic-version: 2026-10-21` | `x-api-key` | The Messages API has no store flag. API data is not used for training by default. | `claude-haiku-5-5` |

Choices:

- **OpenAI: the Responses API, not Chat Completions.** xAI already uses the same request and reply shape (`input` with role messages; `output_text` parts; usage with cached and reasoning tokens). So one client and one parser serve both providers. The Responses API also has `"store": false`.
- **Anthropic** (from the `claude-api` skill; Rust has no official SDK, so the client uses raw HTTP):
  - The system prompt is the top-level `system` field.
  - `max_tokens` is 16,000. `output_config.effort` is `low`, for short and fast answers.
  - The client sends no `thinking`, `temperature`, `top_p` or `top_k`.
  - Claude Sonnet 5.5 and Claude Opus 5.5 send `fallbacks: "default"` with the beta header `server-side-fallback-2026-07-01`. A refused request then gets an answer from a fallback model.
  - The client checks `stop_reason: "refusal"` first and returns it as a bad reply ("the model declined this question").
  - Usage: the input count is `input_tokens` plus the cache read and cache write counts. The cached count is the cache read count.
- Timeout: 20 s for each provider. The addon waits 25 s for a reply.

## 3. Prices (USD per 1M tokens; standard tier, short prompts)

| Provider | Model | Input | Cached input | Output | Source, read on |
|---|---|---|---|---|---|
| xAI | grok-4.3 (default) | 1.25 | 0.20 | 2.50 | docs.grok.com/docs/models, 2026-12-05 |
| xAI | grok-4.7 | 2.00 | 0.50 | 6.00 | same |
| Anthropic | claude-haiku-5-5 (default) | 0.10 | 0.01 | 0.50 | claude-api skill models table (cached 2026-11-03), 2026-12-06 |
| Anthropic | claude-sonnet-5-5 | 2.00 | 0.10 | 10.00 | same |
| Anthropic | claude-opus-5-5 | 4.00 | 0.20 | 20.00 | same |
| OpenAI | gpt-6-luna (default) | 0.10 | 0.01 | 0.50 | developers.openai.com/api/docs/pricing, 2026-12-06 |
| OpenAI | gpt-6.1-terra | 1.00 | 0.05 | 5.00 | same |
| OpenAI | gpt-6.2-sol | 2.00 | 0.10 | 10.00 | same |

The skill gives no cache-read price for Claude Haiku 5.5. The value $0.01 follows the 10 % rule of the other two Anthropic models. The core sets no cache breakpoint, so this has almost no effect.

## 4. Protocol (protocol 2, additive)

- An ask may hold `"llm": {"provider": "anthropic", "model": "claude-sonnet-5-5"}`. Without the field, the core uses `BLENDER_COPILOT_PROVIDER` and `BLENDER_COPILOT_MODEL`, else xAI. Without a model, the core uses the provider's default model. An unknown provider gives `bad_request`, and so does a model id with more than 64 chars.
- `{"type":"status","id":n}` returns `{"type":"status","id":n,"providers":[{"id","label","env_var","key","default_model","models"}]}`. The `key` field is a bool, never the value.
- An LLM answer has `usage.provider` and `totals: [{provider, answers, cost_usd, latency_ms}]` for the core session. **New chat** keeps the totals. A new core process starts them again.

## 5. Addon

- Settings shows a provider picker (xAI, Anthropic, OpenAI) and a model picker with the models of the chosen provider. Both are `AddonPreferences` properties, so Blender saves them. They are not secrets.
- Settings shows a key status for each provider: "set" or "not set", from the `status` reply. It never shows a value, and it has no key entry field. Below the status are the Windows steps: `setx ANTHROPIC_API_KEY "<key>"` (or System Properties > Environment Variables), then restart Blender.
- Each ask sends the `llm` field from the preferences.
- The panel shows a line with the session totals, for example "Session: xAI (Grok) 3 answers $0.0042 · Anthropic (Claude) 1 answer $0.0003".

## 6. Tests

- `crates/copilot-core/tests/providers.rs`:
  - The request shape of each client: URL, key header present, no key in the body, roles, `store` or `system`, effort, fallback.
  - The reply parse and the token counts.
  - Usage to cost for each provider.
  - Errors 401, 429, 503, a timeout and bad JSON for each client.
  - The missing-key text for each provider.
  - No key in any `Debug` string.
- `crates/copilot-core/tests/session.rs`: the choice goes into the LLM job; no key for the chosen provider gives a message that names it, and the router still answers; an unknown provider gives `bad_request`; `status` lists the key states without values; totals per provider.
- Addon unit tests: the provider and model properties, the `llm` field in each ask, and no key in any saved property.
- Real-Blender smoke: the provider picker exists. With the three variables removed from the environment, each provider shows "not set".
