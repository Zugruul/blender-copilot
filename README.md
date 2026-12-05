# blender-copilot

A Blender learning copilot: investigation, preview and a small PoC (local only).

API keys come from the environment only (for example XAI_API_KEY). Never commit them.

- Investigation (state, highlighting, chat, System 1 / LLM split, cost, prior art): [docs/investigation.md](docs/investigation.md).
- PoC: a Rust core (`crates/`) and a thin Python addon for Blender 4.2+ (`addon/blender_copilot`).

## How it works

1. You type a question in the 3D Viewport sidebar (N) > **Copilot** tab.
2. The addon sends the question and a context snapshot (mode, active object, selection, editor, Properties tab, last operator) to the core: one JSON line on stdin of the child process `copilot-cli serve --stdio`.
3. The core's keyword router answers common questions (extrude, bevel, loop cut, modifiers and ~20 more) in under 1 ms, offline, at $0. It answers only when exactly one intent matches and the question names no other target (view, camera, modifier, ...); mixed questions go to the LLM.
4. Other questions go to the xAI Responses API (`grok-4.3` by default). The panel shows the source, latency, tokens and cost of each answer.
5. The addon shows where to act: a key label and a ring at the selection centre in the viewport, an outline of the Properties tab column, a status-bar hint, and a **Show me** button that switches the Properties tab. A ring on one tab is not possible: Blender's Python API gives no rectangle for one tab.

The addon runs no code from the LLM and opens no network socket. The core sends `"store": false` to xAI.

## 1. Build the core

Linux or WSL (for the tests):

```
cargo build --release -p copilot-cli      # target/release/copilot-cli
```

Windows (for Blender on Windows; a Linux build does not run there). In PowerShell, with the Rust MSVC toolchain and the Visual Studio C++ build tools:

```
cargo build --release -p copilot-cli      # target\release\copilot-cli.exe
```

Manual test: `copilot-cli ask "how do I bevel?"` prints one JSON answer line.

## 2. Install the addon

1. Zip the folder `addon/blender_copilot` (the zip holds the folder `blender_copilot/`).
2. Blender > Edit > Preferences > Add-ons > Install from Disk, pick the zip, enable **Blender Copilot**.
3. In the addon preferences, set **Core path** to the full path of `copilot-cli.exe`. Alternatives: set `BLENDER_COPILOT_CORE`, or put the binary in `blender_copilot/bin/`.

## 3. Environment

| Variable | Use | Required |
|---|---|---|
| `XAI_API_KEY` | xAI API key for open questions | No: without it, shortcut answers still work |
| `BLENDER_COPILOT_CORE` | Path of `copilot-cli` when the Core path preference is empty | No |
| `BLENDER_COPILOT_MODEL` | xAI model (default `grok-4.3`; priced: `grok-4.3`, `grok-4.7`) | No |

- Never put the key in a file in this repository. `.gitignore` ignores `.env` and `*.env`.
- The core reads the key at each call and never logs it (`Debug` redacts it).
- On Windows, set a user variable (`setx XAI_API_KEY "<key>"` or System Properties > Environment Variables), then restart Blender. A variable set in a WSL shell is not seen by a Blender started from Windows.

## 4. Gate

```
cargo fmt --all -- --check && cargo clippy --all-targets -- -D warnings && cargo test --all && python3 -m unittest discover -s tests
```

The tests use no network and no Blender: the LLM client uses a fake transport, the addon tests use a fake core script and fake contexts.

## Code rules

The Rust code follows the [Google Rust style guide](https://google.github.io/styleguide/rustguide.html) (rustfmt, clippy, docs on public items). Two project rules are stricter than the guide:

- `#![forbid(unsafe_code)]` in both crates.
- No `unwrap`/`expect` in non-test code of `copilot-core` (`clippy::unwrap_used` and `clippy::expect_used` are denied).

## Limits of the PoC

- Not tested in a real Blender yet: the bpy modules (`panel.py`, `operators.py`, `highlight.py`, `prefs.py`) are only compiled and smoke-tested with mocked Blender modules.
- The cost assumes that xAI's `output_tokens` includes the reasoning tokens (as in the OpenAI-compatible Responses API). Check one real reply.
- Out of scope: voice, screenshots to a vision model, exact rings on single buttons, embeddings, an extension manifest.
