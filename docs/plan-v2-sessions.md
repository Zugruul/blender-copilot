# Plan v2 sessions: subscription backends, long-lived sessions, Clear, auto-compact

Source: the approved plan of lane blender-copilot-sessions (round 3, 2026-12-05), copied below from section 1 to section 5. Sections 6 and 7 of the report (review rounds) are left out.

## Decisions

- **One session for each model.** The brief says "One or more sessions, one per model, switchable in the panel". The pool key is `(provider, resolved access, model)`. `session_open` with a key that exists returns that session with `existing: true`. A second session of the same model is out of scope; it needs only a pool keyed by id.
- **API keys come from environment variables only.** Settings shows the key status only and has no key field. The subscription backends never read a CLI credential file (`~/.claude/.credentials.json`, `~/.codex/auth.json`) or a keychain. Their status comes from `--version`, the CLI's own status command and an optional ping turn.
- **Queue test (review round 3, finding 1).** The second of two queued asks has no `History:` block when no router turn came between the two asks. When a router turn came between them, the second ask carries only that router turn. The live context already holds the first answer.
- **Stopped turn (review round 3, finding 2).** A stopped turn is stored with its partial text and the suffix `[stopped]`, and `seen_seq` moves to its `ask_seq`, because the live context holds it. After a respawn, the replay holds the stopped turn with `[stopped]`.

## 1. Answer

The plan works with the installed CLIs. I verified each point by running the CLIs (section 3). New in round 2 are rows 5, 7, 8 and 9.

| # | Item | Result |
|---|---|---|
| 1 | Claude Code long-lived session | Works. `claude -p --input-format stream-json --output-format stream-json --verbose --include-partial-messages`. One process answered 3 turns and kept the history. |
| 2 | Claude Code lock-down | Works. `--tools ""` gives `tools: []`. `--strict-mcp-config --setting-sources ""` gives `mcp_servers: []`. `--disable-slash-commands` gives 0 slash commands. `--permission-mode dontAsk`. `--no-session-persistence` writes no transcript (`~/.claude/projects`: 287 entries before and after). Do not use `--bare`: its help says OAuth is never read. |
| 3 | Claude Code model and Stop | `--model haiku` resolves to `claude-haiku-5-5`. `sonnet` resolves to `claude-sonnet-5-5`. An `interrupt` control request ends a turn in 0.02 s, and the process answers the next turn. |
| 4 | Claude Code subscription check | `system/init` has `apiKeySource: "none"` on each turn. `claude auth status --json` has `apiProvider: firstParty`, `authMethod: claude.ai`. |
| 5 | Claude system prompt from a file | `--system-prompt-file <path>` works in stream-json mode. The answer followed the file's rule, with `apiKeySource: none` and `tools: []`. |
| 6 | Codex long-lived session | Works. `codex app-server` (stdio JSON-RPC, marked experimental): `initialize`, `thread/start` (`ephemeral`, `read-only`, `approvalPolicy: never`, `baseInstructions`), `turn/start`, `item/agentMessage/delta`. Ephemeral threads write no session file (598 files before and after). |
| 7 | Codex lock-down, corrected | `-c mcp_servers={}` **does not work**. The user's MCP server still started with its tools (`serverInfo` and `tools` filled). The fix: read the names with `codex mcp list --json`, then pass `-c mcp_servers.<name>.enabled=false` for each name. With that, `config/read` shows `enabled: false`, and `mcpServerStatus/list` shows `serverInfo: null` and 0 tools. `-c notify=[]` and `-c model_provider="openai"` work (`config/read` shows both). **`-c profile=""` stops the app-server from starting** ("legacy `profile = \"\"` config is no longer supported"), so the plan does not use it. |
| 8 | Codex `effort: "low"` | `turn/start` with `effort: "low"` is accepted for `gpt-6-luna` (WSL) and `gpt-5.6-luna` (Windows). The turns completed. `model/list` lists `low` in the efforts of each model. |
| 9 | Codex models differ by machine | WSL 0.173.0: `model/list` lists `gpt-6-luna` and 7 more models. **Windows 0.144.4: `model/list` lists only `gpt-5.6-luna`.** A `gpt-6-luna` turn there fails: "The 'gpt-6-luna' model is not supported when using Codex with a ChatGPT account" (`model_not_found`). So the Codex model list must come from `model/list` at run time. |
| 10 | Codex fallback | `codex exec --json --ephemeral` has no text deltas. It takes 3.3 s to 3.7 s for each question and sends 15,140 input tokens. It is the fallback only. |
| 11 | Windows | `codex.exe` 0.144.4 is on PATH and signed in with ChatGPT. Through the locked-down app-server, a `gpt-5.6-luna` turn had a TTFT of 1.05 s. **Claude Code is not installed on Windows.** |
| 12 | TTFT (WSL) | Claude Code Haiku: 1.26 s cold, 0.66 s pre-warmed, 0.64 s to 2.57 s for later turns. Codex `gpt-6-luna` locked down: 2.05 s to 2.42 s for the first turn, 0.73 s and 0.79 s for later turns. API rows: no key. |

Recommendation: build both CLI backends on their long-lived modes behind one streaming session trait, which also wraps the feat/v2 API clients. Each session holds a "seen" mark, so the CLI context always matches the core history (2.6). Check the subscription at each start (2.1).

## 2. Plan

### 2.1 Backends and the session trait (`crates/copilot-core/src/backend/`)

The feat/v2 trait `LlmProvider::complete(&ChatRequest) -> ChatReply` (`provider/mod.rs:150-160`) stays unchanged. A new trait holds a live conversation:

```rust
pub trait ChatSession: Send {
    fn backend(&self) -> BackendId;          // ApiKey(ProviderId) | Cli(CliKind)
    fn model(&self) -> &str;
    fn usable(&self) -> Usable;              // Yes | NoKey(var) | CliMissing | CliSignedOut | Dead(reason)
    fn warm(&mut self) -> Result<(), CoreError>;   // spawn and handshake, no question
    fn send(&mut self, turn: &TurnInput, sink: &mut dyn FnMut(StreamEvent))
        -> Result<TurnResult, CoreError>;
    fn interrupt(&mut self);                 // Stop; the session stays usable
    fn restart(&mut self) -> Result<(), CoreError>; // empty live context (Clear, respawn)
    fn state(&self) -> SessionState;         // Cold | Warming | Ready | Busy | Compacting | Dead(reason)
}
```

- `TurnInput { replay: Option<String>, question_block: String }`. `replay` is the `History:` block of 2.6.
- `StreamEvent::TextDelta(String)`. `TurnResult { text, tokens, context_tokens, cost, ttft_ms, total_ms, stopped }`. `Cost` is `Billed(f64)` (API key), `Notional(f64)` (Claude subscription) or `Included` (Codex subscription; tokens only).
- **`ApiSession`** wraps each feat/v2 client. It does not keep its own history: it builds the request from the core memory for each turn. So it needs no replay. `Transport` gets `post_json_stream(url, headers, body, on_line)`: Anthropic SSE `content_block_delta`, Responses SSE `response.output_text.delta`. Tests use mocked HTTP only.
- **`ClaudeCodeSession`** (`backend/claude_code.rs`): one process. The core writes the system prompt to `system.txt` in a new empty temporary folder, which is also the working folder. Arguments: `-p --input-format stream-json --output-format stream-json --verbose --include-partial-messages --model <alias> --tools "" --system-prompt-file <folder>/system.txt --no-session-persistence --setting-sources "" --strict-mcp-config --disable-slash-commands --permission-mode dontAsk`. No prompt text goes on the command line, so a Windows `.cmd` shim cannot cut it (finding 9).
  - A turn goes on stdin as `{"type":"user","message":{"role":"user","content":"..."}}`.
  - The core reads `stream_event` with `content_block_delta`/`text_delta`, then `result` (`usage`, `total_cost_usd`, `duration_ms`, `ttft_ms`, `is_error`, `terminal_reason`).
  - On each `system/init` (one comes for each turn), the core requires `tools == []`, `mcp_servers == []` and `apiKeySource == "none"`. Else the session ends with `Dead("not locked down")` or `Dead("not on the subscription")`, and the answer says why.
  - Stop: `{"type":"control_request","request_id":"<n>","request":{"subtype":"interrupt"}}`.
  - The cost of one turn is the change in `total_cost_usd`, because the value grows for each turn of a process.
- **`CodexSession`** (`backend/codex.rs`): one `codex app-server` process (stdio).
  - Before spawn, the core runs `codex features list` and `codex mcp list --json` (10 s limit each). It keeps only the MCP server names; it never prints or stores the entries.
  - Process flags:
    - `--disable <f>` for each of `apps browser_use computer_use hooks image_generation multi_agent plugins shell_tool unified_exec view_image skill_search tool_suggest goals sleep_tool in_app_browser` that the version lists. 0.144.4 has no `view_image`, `skill_search` or `sleep_tool`.
    - `-c mcp_servers."<name>".enabled=false` for each MCP server name. The name is quoted as a TOML key.
    - `-c web_search="disabled"`, `-c notify=[]`, `-c model_provider="openai"`.
    - Not `-c mcp_servers={}`: it undoes the `enabled=false` overrides.
    - Not `-c profile=""`: the app-server does not start with it.
  - Handshake: `initialize {clientInfo}`, the `initialized` notification, then `account/read`. The core requires `account.type == "chatgpt"`. Then it calls `config/read {cwd, includeLayers: true}` and requires `model_provider == "openai"`, `notify == []` and `enabled == false` for each MCP server. It also checks the two endpoint keys (round 3, finding 3):
    - `openai_base_url` is absent (`null`). Probe: `openai_base_url set: False`.
    - `chatgpt_base_url` has no entry in `origins`, which means that it is the built-in default and not a value from a user or project file, and it starts with `https://chatgpt.com/`. Probe: `chatgpt_base_url set: True | official openai/chatgpt host: True | origin layer: None`.
    - Else the session ends with `Dead("custom endpoint in config.toml")`. The panel names the key and says: "remove it from config.toml or use API key access".
    - The same rule covers `model_providers`: an entry in `origins` for `model_providers.openai` ends the session the same way. Then it calls `mcpServerStatus/list` and requires `serverInfo == null` and 0 tools for each server. If a check fails, the session ends with `Dead(<which check>)`.
  - `model/list` at warm time gives the models of the Settings picker for that machine (2.3).
  - `thread/start {cwd: <empty temp folder>, ephemeral: true, sandbox: "read-only", approvalPolicy: "never", baseInstructions, model}`. Each turn is `turn/start {threadId, input:[{type:"text",text}], effort:"low"}`. If a turn returns an error that names `effort`, the core drops the field for that session and logs it once.
  - Events: `item/agentMessage/delta`, `thread/tokenUsage/updated` (`last.inputTokens` is the context size), `turn/completed`, and `error`. Stop: `turn/interrupt`. A request from the server (an approval) gets a decline at once and a log line.
- **Codex `exec` fallback**: `codex exec --json --ephemeral --ignore-user-config --skip-git-repo-check -s read-only -m <model>`. The core uses it only when the app-server fails its handshake for a reason that is not a subscription or lock-down check. It has no streaming and no history, so each question carries the full replay (2.6). The panel shows "Codex (no streaming)".
- **Child environment in Subscription mode**: the core removes the variables that move a turn to an API key or another endpoint: `ANTHROPIC_API_KEY`, `ANTHROPIC_AUTH_TOKEN`, `ANTHROPIC_BASE_URL`, `CLAUDE_CODE_USE_BEDROCK`, `CLAUDE_CODE_USE_VERTEX`, `CLAUDE_CODE_USE_FOUNDRY`, `OPENAI_API_KEY`, `CODEX_API_KEY` and `OPENAI_BASE_URL`. The impl confirms each name in the vendor docs. A deny list cannot be complete, so the positive checks above (`apiKeySource`, `account.type`, `model_provider`) are the real guard (finding 5).
- The core never reads `~/.claude/.credentials.json`, `~/.codex/auth.json` or a keychain.
- **`backend/process.rs`**: spawn with piped stdio, a reader thread into a channel, stderr kept in a 4 KiB ring buffer (shown only on failure, with token-like strings masked), and kill on drop.
- **Time limits** (finding 4). The feat/v2 limit of 20 s for each call is for one blocking reply. Streaming turns use three limits:

| Limit | Value | What happens |
|---|---|---|
| Time to first token | 20 s | time-out error; the session stays, and the turn is interrupted |
| Gap between deltas | 15 s | time-out error; the turn is interrupted |
| Total for one turn | 120 s | time-out error; the turn is interrupted |
| Warm handshake (spawn to Ready) | 30 s | `Dead("did not start")` |
| Status calls (`--version`, `auth status`, `features list`, `mcp list`) | 10 s each | status `error` |
| Compaction summary | 15 s | extractive fallback (2.7) |

  The addon waits 25 s for the first `answer_delta`, a `queued` line or the `answer`. Each `answer_delta` for that `id` resets its wait to 25 s. A `queued` line pauses the wait for that `id` until its first `answer_delta` (2.6a). The core time limits start when the core sends the question to the CLI, not when the ask arrives, so time in the queue never counts.
- **API sessions** keep the feat/v2 timeout of 20 s (`llm.rs` `TIMEOUT`) when they do not stream. Streaming API turns use the three limits.

### 2.2 Finding the CLIs, and status

Lookup order, like the feat/v2 voice tools:

1. The path in Settings.
2. Known install folders. Windows: `%USERPROFILE%\.local\bin\claude.exe` (native installer), `%APPDATA%\npm\claude.cmd`, `%LOCALAPPDATA%\Programs\OpenAI\Codex\bin\codex.exe`, `%APPDATA%\npm\codex.cmd`. Linux and macOS: `~/.local/bin/claude`, the npm global bin folder.
3. PATH.

Prefer `.exe`. A `.cmd` shim runs through Rust `Command` (std escapes batch-file arguments since 1.77; rustc here is 1.99.0). The arguments are short, because the system prompt goes in a file (Claude) or in `thread/start` (Codex).

The status of each CLI is one of: `not found`, `found, not signed in`, `signed in (<plan>)`, `not on the subscription` or `error: <text>`. The core gets it from `<cli> --version`, then `claude auth status --json` (only `loggedIn`, `authMethod`, `apiProvider` and `subscriptionType`) or `codex login status` (the first line, with any e-mail masked). **Check** in Settings can send a tiny ping turn ("Say OK."). It is never automatic, because it uses a turn of the plan.

### 2.3 Settings (addon preferences; not secrets)

| Setting | Values | Default |
|---|---|---|
| Anthropic access | Auto \| API key \| Subscription (Claude Code) | Auto |
| OpenAI access | Auto \| API key \| Subscription (Codex) | Auto |
| xAI access | API key (no official signed-in CLI) | API key |
| Claude Code path, Codex path | text, empty = auto | empty |
| Claude Code model | haiku, sonnet, opus | haiku |
| Codex model | from `model/list` on this machine | the first of `gpt-6-luna`, `gpt-5.6-luna` that `model/list` lists, else the `model/list` default |
| Pre-warm on start | on/off | on |
| Context budget for each session | 2,000 to 32,000 tokens | 6,000 |
| Auto-compact at | 50 % to 95 % of the budget | 70 % |
| Keep recent turns | 1 to 8 | 3 |
| Close an idle session after | 5 to 60 min | 15 min |
| Live sessions at most | 1 to 4 | 3 |

- **Auto** (finding 11): a Blender `EnumProperty` default is a constant, so the default is `AUTO`. The core resolves Auto at each status check: an API key when the key variable is set, else the subscription when the CLI is signed in, else API key (which then gives the "no key" reply). An API key wins, so a feat/v2 user who set a key keeps paying through the key, as before. Settings shows the result, for example "Auto: Subscription (Claude Code)". A stored explicit value never changes by itself.
- The Codex model is stored as text. When the stored model is not in `model/list` on this machine, the core uses the default rule above, logs it once, and Settings shows "gpt-6-luna is not available here; using gpt-5.6-luna".

### 2.4 Protocol (protocol 2, additive)

- `pong` gets `"features": ["stream", "sessions", "cli"]`. The addon uses the new requests only when the feature is listed.
- `ask` may hold `"session": "s2"`, else `"llm": {"provider", "model", "access": "auto"|"api"|"cli"}`. An ask without either uses the active session.
- New requests and replies:

| Request | Reply |
|---|---|
| `session_open {backend:{provider, access}, model, warm}` | `session {session, label, state, existing}`. When a session with the same `(provider, resolved access, model)` exists, the core returns it with `existing: true`; it opens no second one (2.6). |
| `session_list` | `sessions [{session, label, backend, model, state, turns, context_tokens, budget, compacted, cost, answers, ttft_ms_last, ttft_ms_median}]` |
| `session_clear {session}` | `session_cleared {session}` |
| `session_close {session}` | `session_closed {session}` |
| `warm {session}` / `warm_cancel {session}` | `session {state}` updates |
| `stop {id}` | the answer ends with `"stopped": true`. For a queued ask, the core removes it from the queue and answers it with `"stopped": true` and no text (2.6a). |
| (an ask to a CLI session that is busy, warming or compacting its swap) | `queued {id, session, position}` at once, then the normal `answer_delta` lines and `answer` when its turn comes (2.6a). |

- While an LLM answer streams, the core writes `answer_delta {id, session, text}` lines, then the final `answer`. The final answer holds `usage.ttft_ms`, `usage.access`, `usage.cost_kind` and `memory {turns, tokens, budget, compacted, summary_tokens}`. The core holds back a line that starts with `{` until the line ends. So the highlight JSON line never shows in the panel and is never spoken.
- `session` updates carry `state` (`cold`, `warming`, `ready`, `busy`, `compacting`, `dead`) and, for `dead`, a `reason`.
- `status` adds `cli: [{kind, path, found, version, signed_in, plan, on_subscription, models, problem}]`.

### 2.5 Speed

1. Router first: the feat/v2 router answers common asks with no backend call. The core stores the router turn; the CLI context gets it through the replay of 2.6.
2. Pre-warm: on addon enable, the addon starts the core and sends `warm` for the default session when its backend is usable. The core warms on a background thread. Measured: Claude TTFT 0.66 s warm against 1.26 s cold; Codex reached a ready thread in 1.07 s.
   - `warm_cancel` comes only from addon unregister, from **Clear** (before the warm-up again) and from the idle close. **Stop** sends only `stop {id}` and `speak_stop`, so it never kills a warm process (finding 12).
3. Streaming: the panel adds each `answer_delta` to the open message. It redraws at most 10 times a second.
4. TTS on the first sentence: when TTS is on, the core cuts the stream into sentences (`.`, `!`, `?` or a line end, outside numbers like "1." and "4.5"). It speaks each full sentence while the rest streams. One TTS child for each answer reads sentences on stdin (feat/v2 `Running::send`, `voice/runner.rs:122`). A new question or **Stop** sends `speak_stop`.
5. Compact scene summary: at most 256 estimated tokens (1,024 chars), from feat/v2 `ContextSnapshot::prompt_json` (`context.rs:265`). Fields in priority order: `mode`, `active_object {name, object_type, verts, edges, faces}`, `selected_count`, `edit_counts`, `select_mode`, `hover`/`editor`, `properties_tab`, `button`, `recent_operators` (at most 5 ids), `selection {modifiers, materials}`, `areas`. When the text is too long, the core drops fields from the end of the list. The summary goes with each question. The core history stores the question without the scene, so a replay or a summary never holds an old scene.
6. Fast defaults: Haiku and the fast Codex model of 2.3. Bigger models are in the pickers.

### 2.6 Sessions, the seen mark, Clear

- **One session for each model** (finding 7). The brief says "One or more sessions, one per model, switchable in the panel". So the pool key is `(provider, resolved access, model)`, and each session has an id (`s1`, `s2`, …). `session_open` with a key that exists returns that session with `existing: true`. The **+** button opens a session for another backend or model. The impl writes this decision in `docs/plan-v2-sessions.md`. A second session of the same model is out of scope; it needs only a pool keyed by id.
- Each session has its own memory (a feat/v2 `Conversation`), compact summary, epoch, cost, answer count and TTFT stats (last and median).
- **The seen mark** (finding 1). Each CLI session holds `seen_seq`: the highest core `ask_seq` that its live context has received. Before each CLI turn:
  1. When the live context is new (first turn after a spawn, a respawn or a new Codex thread), the core sends `Memory: <summary>` (if any) plus all kept turns as one `History:` block in front of the question.
  2. Else the core sends each stored turn with `ask_seq > seen_seq` (router turns, LLM turns of another order) as a `History:` block in front of the question.
  3. After the turn, `seen_seq` becomes the turn's `ask_seq`.
  4. A stopped turn (Stop on the running turn, 2.6a) is stored with its partial text and the suffix `[stopped]`, and `seen_seq` moves to its `ask_seq`, because the live context holds it (Claude keeps the process after `aborted_streaming`; Codex `turn/interrupt` keeps the thread). So the next turn does not replay it, and the replay after a respawn holds it with `[stopped]`.

  These cases use the rule: a router answer then a CLI follow-up, an idle close or pool close then an ask, a crash (`Dead`) then a respawn, and a compaction (2.7). The `exec` fallback has no live context, so each question carries case 1. **Clear** and **New chat** empty the memory first, so the new context gets no replay.
- **The usable gate** (finding 2). feat/v2 `Session::ask` uses `has_key = self.keys.has_key(choice.provider)` for two rules (`session.rs:179-180, 204-210`): the follow-up skip of the router and the "no key" reply. Both rules change to `session.usable() == Yes`. An API session is usable when its key is set. A CLI session is usable when the CLI is found, signed in and on the subscription. The "no key" reply gets a CLI form, for example "Claude Code is not signed in: open a terminal, run `claude` once and sign in" or "Claude Code was not found: set its path in Settings". The router still answers in every case.
- Panel: a session drop-down above the messages ("Claude Code · haiku", "Codex · gpt-6-luna", "Anthropic API · claude-haiku-5-5"), **+** to open a session, and **Clear** for the shown session. A switch does not kill the other sessions.
- Pool limit: when more than "Live sessions at most" processes run, the core closes the process of the session that was idle longest. The session keeps its core memory, and its next ask respawns with the replay. The idle close works the same way.
- **Clear**: the core sends `interrupt`, then `warm_cancel`. It kills the Claude process, or starts a new ephemeral thread in the same Codex app-server. It empties the memory and the summary of that session, sets `seen_seq` to the current `ask_seq`, starts a new epoch (late answers are not stored, as in feat/v2 `reset`), and warms again in the background.
- **New chat** (feat/v2 `reset`) does the same as Clear for the active session.

### 2.6a One turn at a time: the ask queue (round 3, finding 1)

feat/v2 runs each LLM job on its own worker thread (`crates/copilot-cli/src/main.rs:65-105`, `thread::spawn` for each `Dispatch::Llm`). The addon keeps several asks pending at once (`addon/blender_copilot/core_client.py:59-60, 141`). A Claude process or a Codex thread takes one turn at a time: two stdin lines or two `turn/start` calls would mix or fail. So:

- **Each CLI session has a FIFO queue.** A new ask to a CLI session that is `Busy` or `Warming` goes to the end of the queue. The core writes `queued {id, session, position}` at once. The worker thread of that ask waits on the session's queue (a `Mutex` plus `Condvar`), so `serve` stays as it is: the main loop still reads the next line at once, and a router answer is still written at once.
- **Order**: the asks of one session are sent in arrival order, which is `ask_seq` order. The core builds each question block, with the replay of 2.6, when the ask reaches the front of the queue and not when it arrives. So a queued follow-up sees the answer of the turn in front of it through the live context, not through the replay: the replay holds only the turns stored after the seen mark, for example a router turn between the two asks. The seen mark moves in send order, which is the queue order, so step 3 of 2.6 holds.
- **A new question never interrupts a running turn.** Only **Stop** does.
- **Stop**: `stop {id}` for the running turn sends the interrupt (2.1). The next queued ask then starts. `stop {id}` for a queued ask removes it from the queue and answers `"stopped": true` with no text. Stop never touches the other queued asks.
- **The addon wait**: the 25 s wait for an `id` pauses on its `queued` line and starts again on its first `answer_delta` (2.1). The core time limits start when the question goes to the CLI. So an ask behind a 40 s stream does not time out.
- **Queue limit**: at most 4 asks wait in one session. A fifth ask gets the reply "Copilot is still answering; wait or press Stop" (error code `session_busy`). The router has already had its chance, so a router question never reaches the queue.
- **Clear, New chat, session close, Dead**: each queued ask gets an answer `"stopped": true` with the reason ("context cleared", "session closed", or the `Dead` reason). The pool close and the idle close (2.6) choose only a session with an empty queue and no running turn.
- **Compaction**: the summary runs in its own context (2.7), so it is not in the queue. The swap to the new live context waits until the running turn ends. Asks queued at that time go to the new context, with the replay.
- **API sessions** have no live context: each request carries the core memory. They keep the feat/v2 behaviour, so several asks run in parallel. This is the same as feat/v2 today.
- **Warm-up**: an ask to a `Warming` session is queued and starts when the handshake ends (30 s limit). If the warm-up fails, the queued asks get the `Dead` reason.

### 2.7 Auto-compact

- **Trigger**: after a stored turn, the core computes `conversation_tokens = estimate(summary) + estimate(all kept turns)` (chars / 4, as in feat/v2 `memory.rs`). When the value is at least `threshold × budget` and the session holds more than `keep_recent` turns, the core compacts. For CLI sessions it also compares the measured context with `budget + baseline`: Claude `input + cache_read + cache_write`, Codex `last.inputTokens`. Baseline is the context of the first turn minus that question. Both triggers start the same compaction.
- **Result**: the last `keep_recent` turns verbatim, the active guide's `memory_text` (`guide.rs:417`), and a summary of the older turns of at most 400 tokens. The scene is not in memory; it comes fresh with each question.
- **Where the summary runs** (finding 3): never in the session's own context.
  - Claude: a second short-lived `claude -p` process with the same lock-down flags, `--output-format json`, and `--system-prompt-file` set to the summary prompt. One input, one result, then exit.
  - Codex: a second ephemeral thread in the same app-server, with the same `thread/start` settings and the summary prompt as `baseInstructions`. The core ends the thread after the turn.
  - API: one extra `complete` call with the summary prompt.
  - The summary context does not count against "Live sessions at most". It is killed when its session is cleared or closed. It uses one turn of the subscription or one billed call; the panel counts it in the session cost.
  - Limit 15 s. On failure or time-out, the core uses the extractive summary at $0: each question, plus the first sentence and the shortcut keys of each answer, cut to 400 tokens.
- **Asks during compaction**: the session state is `compacting`, and the session stays usable. An ask during compaction goes to the old live context at once. When the summary is ready, the core swaps the memory to `summary + kept turns + the turns stored since the start`, restarts the live context (Claude: a new process, warmed at once; Codex: a new thread), and resets `seen_seq`. The next ask then gets the replay of 2.6, case 1. If a turn is streaming when the summary is ready, the swap waits until the turn ends.
- **Secrets**: a redactor runs on every text that goes into a summary, a replay block or a CLI stdin line. It masks `sk-…`, `sk-ant-…`, `xai-…`, `Bearer …`, `NAME_KEY=…`/`NAME_TOKEN=…`/`NAME_SECRET=…`, and the value of each key variable of 2.1 when the core's environment holds it. The summary is never written to disk.

### 2.8 TTFT measurement

`copilot-cli perf [--runs 5] [--backends all]` measures through the same backend code that the addon uses. For each backend it measures cold (spawn plus first question), warm-process (pre-warmed, first question) and warm-turn (turns 2 to N), with TTFT and total time. It also logs the effective Codex config checks of 2.1, the model used, and whether `effort` was accepted. A backend with no key or no signed-in CLI gets "no key" or "not signed in". The impl writes the table to `docs/perf-ttft.md` with the date, the machine (WSL or Windows), the CLI versions and the question set.

Preliminary numbers from this plan (2026-12-05, 1 run each, short Blender questions):

| Machine | Backend | Model | Cold TTFT | Warm-process TTFT | Later turns TTFT | Total for each turn | Input tokens for each turn |
|---|---|---|---|---|---|---|---|
| WSL | Claude Code (Max) | claude-haiku-5-5 | 1.26 s | 0.66 s | 0.64 s, 0.68 s, 2.48 s, 2.57 s | 0.87 s to 2.76 s | about 620 to 850 |
| WSL | Claude Code (Max) | claude-sonnet-5-5 | 1.01 s | not measured | 0.41 s, 0.46 s | 0.56 s to 1.77 s | about 600 to 800 |
| WSL | Codex app-server, locked down | gpt-6-luna | 2.05 s to 2.42 s (thread ready at 1.07 s) | not measured | 0.73 s, 0.79 s | 0.96 s to 2.75 s | 5,321 |
| WSL | Codex app-server, user config | gpt-6.1-terra | 3.12 s | not measured | 1.64 s, 1.03 s | 1.26 s to 3.98 s | 11,691 |
| WSL | Codex exec (each question) | gpt-6-luna | no streaming | none | none | 3.35 s, 3.66 s | 15,140 |
| Windows | Codex app-server, locked down | gpt-5.6-luna | 1.05 s | not measured | not measured | not measured | not measured |
| Windows | Claude Code | none | not installed | – | – | – | – |
| both | xAI / Anthropic / OpenAI API | defaults | no key | no key | no key | no key | none |

The Codex locked-down rows of round 1 used `-c mcp_servers={}`, which did not stop the MCP server (row 7 of section 1). The perf run measures again with the corrected flags.

### 2.9 Tests first (all without network)

- `tests/fake_cli/fake_claude.py` and `tests/fake_cli/fake_codex.py`: fake CLIs that speak the same stream formats, recorded from the probes with the ids replaced. Each fake writes the stdin lines it gets to a log file, so a test can assert what the core sent. Modes: slow start, slow stream (30 s with a delta each 2 s), a stall after the first delta, an error result, a crash in a turn, an interrupt, a server approval request, signed out, `apiKeySource: "ANTHROPIC_API_KEY"` in `system/init`, `account.type: "apiKey"`, an MCP server with `serverInfo` set, `model/list` without `gpt-6-luna`, an `effort` error, `config/read` with a user-file `chatgpt_base_url` (an `origins` entry), `config/read` with `openai_base_url` set, and a long stream (40 s) for the queue tests. The Rust tests give the fake through the CLI path setting. (Unix tests. On Windows the same tests use a `.cmd` wrapper, or they are skipped with a reason.)
- Core, backends: the argument list of each CLI (with `--system-prompt-file` and no prompt text; the Codex `--disable` intersection; `mcp_servers."<name>".enabled=false` for each listed name; `notify=[]`; `model_provider="openai"`; no `mcp_servers={}`; no `profile`); the child environment without each variable of 2.1; event parsing (deltas, result, usage, cost delta, init check); each positive check ends the session with its reason (`apiKeySource`, `account.type`, `model_provider`, MCP running, a user-file `chatgpt_base_url`, a set `openai_base_url`, a user-file `model_providers.openai`); the built-in `chatgpt_base_url` with no `origins` entry passes; the Codex model fallback to `model/list`; the `effort` drop; interrupt; the server approval decline.
- Core, time limits: the slow 30 s stream completes; the stall after the first delta ends with a time-out after 15 s; no first token in 20 s gives a time-out; the 120 s total limit (with a test clock); a warm handshake over 30 s gives `Dead`.
- Core, sessions: the usable gate (Subscription mode with no API key answers through the fake CLI; a follow-up skips the router; a signed-out CLI gives the CLI form of the "no key" reply, and the router still answers); `session_open` on an existing key returns it with `existing: true`; the pool limit and the idle close keep the memory; Auto resolves to the API key when a key is set, to the subscription when the fake CLI is signed in and no key is set, and to API key when the fake CLI is signed out.
- Core, ask queue (each asserts the fake CLI's stdin log): two asks to one session give `queued {position: 1}` for the second, then two answers in order with no mixed deltas; the stdin log shows the second question only after the first `result` (Claude) or `turn/completed` (Codex); the second question has no `History:` block when no router turn came between; when a router turn came between the two asks, the second question carries only that router turn; Stop on a queued ask removes it, answers `stopped: true`, and the fake never gets it; Stop on the running turn starts the queued one; an ask queued behind the 40 s stream completes with no time-out; a fifth waiting ask gets `session_busy`; Clear answers every queued ask with `stopped: true`; an ask to a `Warming` session is queued and sent after the handshake; the idle close never picks a session with a queue; two asks to an API session still run in parallel; a router answer is written at once while a CLI turn runs.
- Core, seen mark (each asserts the fake CLI's stdin log): a router turn then a CLI follow-up sends the router turn in a `History:` block; an idle close then an ask sends `summary + kept turns`; a crash then an ask does the same; the `exec` fallback sends the replay with each question; Clear then an ask sends no replay; Stop a turn (Claude and Codex), then ask: the second question has no replay of the stopped turn; then force a respawn and ask: the replay holds the stopped turn with `[stopped]`.
- Core, compaction: the trigger one turn below and at the threshold; the result shape (summary ≤ 400 tokens + N verbatim turns + guide text); the summary runs in a second fake process or thread, and the summary prompt never appears in the main session's stdin log; an ask during compaction is answered at once from the old context; the swap after the summary resets `seen_seq`, and the next ask sends the replay; the extractive fallback on a time-out; a planted `sk-ant-…` in a question appears in no summary and no replay block; no secret in any `Debug` string.
- Core, other: the highlight hold-back in the stream, sentence cutting for TTS, the scene summary budget and drop order, status parsing with the e-mail dropped.
- API streaming: SSE parsers for Anthropic and Responses over a fake transport.
- CLI `serve`: `session_open` (new and existing), `answer_delta` lines then `answer`, `queued` then `answer`, `session_clear`, `stop` (running and queued), `status` with `cli`.
- Addon: the access enum with `AUTO` as its default; the Codex model list from `status`; the session drop-down and Clear; delta append and the 25 s wait reset on each delta; a `queued` line pauses the wait, and the panel shows "Waiting for the answer in front (1)"; Stop on a queued ask; the TTS sentence queue; the pre-warm on register and `warm_cancel` on unregister; Stop sends no `warm_cancel`; no secret in any saved property.
- Real-Blender smoke (`scripts/smoke.sh`): the Settings access pickers exist with Auto; the session list holds the default session; with a fake CLI on the path, an ask gives deltas then an answer; Clear empties the memory line; a router answer then a follow-up reaches the fake CLI with the replay.

### 2.10 Order for the impl

1. Wait for the orchestrator. Then `git merge main` (feat/v2 merged).
2. `docs/plan-v2-sessions.md` from this report, with the decision "one session for each model" (2.6).
3. In each step, tests first, then code: process wrapper and time limits → `ChatSession` and `ApiSession` (no streaming) → usable gate in `Session::ask` → Claude Code backend + fake → Codex backend + fake (lock-down and positive checks, endpoint checks) → session pool, ask queue, seen mark, Clear, protocol → streaming deltas and API SSE → scene summary budget → auto-compact → CLI status, lookup and Auto → addon Settings, session drop-down, Clear, deltas, TTS queue, pre-warm → `copilot-cli perf` and `docs/perf-ttft.md` (WSL, and Windows when Claude Code is installed there) → smoke.
4. Gate: `cargo fmt --all -- --check && cargo clippy --all-targets -- -D warnings && cargo test --all && python3 -m unittest discover -s tests`, then `scripts/smoke.sh` (paste the PASS/FAIL lines).

## 3. Evidence

All commands ran on 2026-12-05 from a temporary folder (WSL unless the row says Windows). The probe scripts were in the session scratchpad and are removed. The probes printed only chosen fields; never a full config, an e-mail or a credential.

### 3.1 Round 1 evidence (still valid)

| Fact | Command | Output (short) |
|---|---|---|
| Versions | `claude --version`; `codex --version` | `2.1.337 (Claude Code)`; `codex-cli 0.173.0` |
| Claude flags | `claude --help` | `--input-format "stream-json"`, `--include-partial-messages` (print mode only); `--tools "" for none`; `--no-session-persistence`; `--bare` "OAuth and keychain are never read"; `--permission-mode` has `dontAsk`; `--strict-mcp-config`; `--setting-sources`; `--disable-slash-commands`; `--system-prompt` |
| Claude sign-in | `claude auth status --json` (fields filtered) | `loggedIn: True, authMethod: claude.ai, apiProvider: firstParty, subscriptionType: max` |
| Claude session | probe, 3 turns, one process | `init ... model: claude-haiku-5-5 tools: [] mcp: [] slash: 0 apiKeySource: none permissionMode: dontAsk`; TTFT 1.26 s, 0.68 s, 2.48 s; "You asked: How do I extrude a face?"; `files in cwd: []`; projects 287 → 287 |
| Claude warm | probe, 4 s wait before the first question | `ttft=0.66s total=1.19s` |
| Claude interrupt | interrupt probe | `control_response ... success`; `result ... terminal_reason: aborted_streaming ... after interrupt: 0.02s`; next turn `success 'OK.'` |
| Codex protocol | `codex app-server generate-json-schema --out <tmp>` | methods `initialize, thread/start, turn/start, turn/interrupt, thread/compact/start, model/list, account/read`; `ThreadStartParams` has `baseInstructions, cwd, ephemeral, model, sandbox, approvalPolicy` |
| Codex sign-in | `codex login status`; `account/read` | "Logged in using ChatGPT"; `type: chatgpt, planType: prolite` |
| Codex, user config | app-server probe, no flags | `model: gpt-6.1-terra`; `inputTokens 11691`; `hook/started: 1`; sessions 598 → 598 |
| Codex exec | `codex exec --json --ephemeral --ignore-user-config --skip-git-repo-check -s read-only -m gpt-6-luna` ×2 | no deltas; 3.66 s and 3.35 s; `input_tokens 15140` |
| Windows Codex | `where codex`; `codex --version`; `codex login status` | `...\AppData\Local\Programs\OpenAI\Codex\bin\codex.exe`; `codex-cli 0.144.4`; "Logged in using ChatGPT" |
| Windows Claude | `where claude`, `where claude.exe`, PowerShell `Get-Command claude`; checks for `%USERPROFILE%\.local\bin\claude.exe`, `%APPDATA%\npm\claude.cmd`, `%USERPROFILE%\.claude` | not found for each one |
| feat/v2 key gate | `crates/copilot-core/src/session.rs:179-180, 204-210` (feat/v2 02e9151) | `let has_key = self.keys.has_key(choice.provider); let follow_up = ... && has_key;` and `if !has_key { return Dispatch::Reply(no_key_response(...` |
| feat/v2 trait, memory, scene | `provider/mod.rs:150-160`; `memory.rs` (`MAX_TURNS = 8`, `TOKEN_BUDGET = 1_200`); `context.rs:265` (`prompt_json`) | as cited in 2.1, 2.5, 2.7 |

### 3.2 Round 2 evidence (new)

| Fact | Command | Output (short) |
|---|---|---|
| `profile=""` breaks startup | `codex app-server -c 'profile=""' --print-startup-config` | `"detail":"legacy \`profile = \"\"\` config is no longer supported; use \`--profile \` with \`.config.toml\` instead"` … `Error: startup configuration unavailable` |
| `notify` and `model_provider` overrides | `codex app-server -c 'notify=[]' -c 'model_provider="openai"' --print-startup-config` (exit 0), then `config/read` in the probe | `effective: model_provider= openai \| notify= [] \| web_search= disabled` |
| `--print-startup-config` shows no effective config | same | `{"appServerVersion":"0.173.0","configRequirements":{"supportsIndependentSpeedModes":true,"requirements":null}}` |
| Config read method exists | schema `ClientRequest.json` | `config/read`, `configRequirements/read`; `ConfigReadParams {cwd, includeLayers}` |
| `mcp_servers={}` does not stop the server | probe with `-c mcp_servers={}` | `mcp entry aseprite ... enabled: True`; status `serverInfo: <dict>`, `tools: <dict>` |
| `enabled=false` stops it | probe with only `-c mcp_servers.aseprite.enabled=false` | `enabled: False`; status `serverInfo: <NoneType>`; `mcp tools count: [0]`; turn completed, TTFT 1.4 s |
| MCP names before spawn | `codex mcp list --json` (names only) | WSL `['aseprite']`; Windows `['codex_app', 'cua_repl', 'node_repl']` |
| `effort: "low"` | probe `turn/start {effort: "low"}` | WSL `gpt-6-luna`: "accepted", `turn status: completed ttft: 2.42` (and 2.05 in a second run); Windows `gpt-5.6-luna`: "accepted", `completed ttft: 1.05` |
| Efforts per model | `model/list` | `gpt-6-luna ... ['low', 'medium', 'high', 'xhigh', 'max']` |
| Windows models | `model/list` through `cmd.exe /c codex app-server` | `models: [('gpt-5.6-luna', True, ['low', ...])]` |
| `gpt-6-luna` fails on Windows | turn on `gpt-6-luna` (0.144.4) | `"The 'gpt-6-luna' model is not supported when using Codex with a ChatGPT account.","code":"model_not_found"`; `turn status: failed` |
| Windows features | `codex features list` (0.144.4), kept by the probe | `['apps', 'browser_use', 'computer_use', 'hooks', 'image_generation', 'multi_agent', 'plugins', 'shell_tool', 'unified_exec', 'tool_suggest', 'goals', 'in_app_browser']` |
| Codex user config default model | `config/read` | WSL `model= gpt-6.1-terra`; Windows `model= gpt-5.6-sol` (so the core always sends `model`) |
| `--system-prompt-file` | probe with the prompt in a file in the empty folder | `init apiKeySource: none tools: []`; `result starts with BLENDERCHECK: True is_error: False`; folder holds only `system.txt` |

### 3.3 Round 3 evidence (new)

| Fact | Source | Output (short) |
|---|---|---|
| feat/v2 runs each LLM job on its own thread | `crates/copilot-cli/src/main.rs:65-105` (feat/v2 02e9151) | `Dispatch::Llm(job) => { ... workers.push(thread::spawn(move \|\| { ... client.ask(...)` |
| The addon keeps several requests pending | `addon/blender_copilot/core_client.py:20, 59-60, 141` (feat/v2) | `REPLY_TIMEOUT_S = 25.0`; `self._pending = {}`; `self._pending[request_id] = self._clock()` |
| Codex endpoint keys in the effective config | `config/read {cwd, includeLayers: true}` on the plain app-server (WSL, no values printed) | `openai_base_url set: False ...`; `chatgpt_base_url set: True \| official openai/chatgpt host: True \| origin layer: None` |

## 4. Still unknown, and how to find out

| Unknown | How to find out |
|---|---|
| Claude Code on Windows: install, sign-in, TTFT | The user installs Claude Code on Windows and runs `claude` once to sign in. The impl then runs `copilot-cli perf` on Windows. |
| Does the Codex app-server run two threads at once (the summary thread of 2.7 while the main thread streams)? | A fake-free check in the perf run: start a summary thread while a turn streams. If it waits, the core runs the summary as a short-lived second app-server process. |
| The vendor names of the variables in 2.1 beyond the three verified ones | The impl reads the Claude Code and Codex docs for each name. The positive checks guard billing in any case. |
| Does `--effort low` work with Haiku in Claude Code? | The perf run tries it; the core keeps the flag only when `system/init` and `result` show no error. |
| Does the SAPI TTS script read more than one line on stdin? | A feat/v2 voice test with two lines. |
| Subscription rate limits under copilot use (Max, ChatGPT prolite) | The perf run reads `rate_limit_event` (Claude) and `account/rateLimits/updated` (Codex). Settings shows the last value. |
| TTFT variance (1 run each here), and Codex numbers with the corrected MCP flags | `copilot-cli perf --runs 5` gives the median and the max. |
| The API rows | Set a key in the environment and run `copilot-cli perf`. Without a key the rows stay "no key". |

## 5. Preview changes

Round 3 (finding 2 of review round 2):

- The machine is Windows in the panel and in Settings. The panel's drop-down holds one session for each key: "Codex · gpt-5.6-luna" (ready, the shown session) and "Anthropic API · claude-haiku-5-5" (no key). Claude Code is "not found" on this machine, so it has no session; Settings says so.
- The other states are in a separate "Session states" legend, as values that one session can take: Warming, Busy with a queue ("Waiting for the answer in front (1)"), Compacting, Dead (not on the subscription; custom endpoint in config.toml), Codex exec fallback (no streaming), Not found, No key, Stopped.
- The **+** button has the note "+ opens a session for another model; a model that is open is selected (existing)".
- The messages show a router turn, then a Codex follow-up with the replay note, a queued second ask, and a stopped answer.
- The "Result" card says "by the same backend, in a second short-lived context". The "Safety" card lists `*_KEY=`, `*_TOKEN=`, `*_SECRET=` and the endpoint check.

Round 2 had added: the states, the replay note, Auto in Settings, one machine in the Settings table, and the Codex models from `model/list`.

