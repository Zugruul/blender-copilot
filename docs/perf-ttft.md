# Time to first token (TTFT) for each backend

Made with `copilot-cli perf --runs 3 --backends all` (crates/copilot-cli/src/perf.rs). The
command uses the same backend code as the addon. TTFT is the wall-clock time from the
send call to the first text delta, so a cold value includes the spawn and the handshake.

Date: 2026-12-06. Machine: WSL. Runs: 3. CLI versions: Claude Code: 2.1.337 (Claude Code), Codex: codex-cli 0.173.0.

Questions: "How do I bevel an edge?", "And how do I make the bevel rounder?", "What does Ctrl+R do in Edit Mode?", "How do I add a material to an object?", "How do I join two objects?".

Cold: spawn plus the first question. Warm-process: a process warmed 1.5 s before its first question. Later turns: turns 2 to N of one process. Values: median (max).

| Backend | Model | Cold TTFT | Warm-process TTFT | Later turns TTFT | Total per turn | Input tokens per turn |
|---|---|---|---|---|---|---|
| Claude Code | haiku | 5.96 s (max 7.68 s) | 4.19 s (max 5.94 s) | 2.40 s (max 2.40 s) | 7.86 s (max 9.86 s) | 1257 |
| Codex | gpt-6-luna | 2.49 s (max 3.19 s) | 0.93 s (max 1.04 s) | 0.80 s (max 0.80 s) | 2.82 s (max 4.58 s) | 5709 |
| xAI (Grok) API | grok-4.3 | no key | no key | no key | – | – |
| Anthropic (Claude) API | claude-haiku-5-5 | no key | no key | no key | – | – |
| OpenAI API | gpt-6-luna | no key | no key | no key | – | – |

## Findings

1. **Claude Code thinks before it answers.** With the full tutor system prompt, Haiku
   streams `thinking_delta` blocks for 2 to 5 s before the first text delta. With a
   one-line system prompt, the same process gives the first text delta after 0.62 s to
   0.69 s. These do not stop the thinking (Claude Code 2.1.337): `--effort low`,
   `--settings '{"alwaysThinkingEnabled":false}'`, `MAX_THINKING_TOKENS=0`,
   `CLAUDE_CODE_DISABLE_THINKING=1`, `CLAUDE_CODE_DISABLE_ADAPTIVE_THINKING=1`, and two
   combinations of them. The JSON highlight and steps schema in the prompt is the likely
   cause. A shorter CLI prompt is a product decision: it drops the guide steps for
   Claude Code answers.
2. **Codex app-server works after a fix.** The first run fell back to `codex exec` on
   every session (15,535 input tokens for each turn, no streaming). The cause: Codex reads
   a quoted key such as `-c mcp_servers."aseprite".enabled=false` as a new server named
   with the quotes and stops with "invalid transport". The core now uses the bare key. An
   MCP server whose name is not a bare key is left to the MCP status check. The app-server
   uses 5,709 input tokens for each turn.
3. **The API backends were not measured.** This machine has no API key, so the rows say
   "no key". The API answers now stream (the SSE modes of the Anthropic Messages API and
   of the xAI and OpenAI Responses APIs). With a key set, `perf` measures their TTFT as
   the wall-clock time to the first streamed delta.
4. **Windows was not measured** in this run.

## The plan's preliminary numbers (for comparison)

| Backend | Cold TTFT | Warm-process TTFT | Later turns TTFT |
|---|---|---|---|
| Claude Code, haiku (one-line prompt) | 1.26 s | 0.66 s | 0.64 s to 2.57 s |
| Codex app-server, gpt-6-luna | 2.05 s to 2.42 s | not measured | 0.73 s, 0.79 s |
