# blender-copilot

A Blender learning copilot: investigation, preview and a small PoC (local only).

API keys come from environment variables only (`XAI_API_KEY`, `ANTHROPIC_API_KEY`, `OPENAI_API_KEY`). The addon has no key field; nothing writes a key to a file. Never commit a key.

- Investigation (state, highlighting, chat, System 1 / LLM split, cost, prior art): [docs/investigation.md](docs/investigation.md).
- PoC: a Rust core (`crates/`) and a thin Python addon for Blender 4.2+ (`addon/blender_copilot`).

## How it works

1. You type a question in the 3D Viewport sidebar (N) > **Copilot** tab and click **Send**, or click **Listen**, say the question and click **Stop** ([Voice](#voice)), or press **Alt+F1** over any editor (**Ask here**), or right-click a button and pick **Ask Copilot about this**. The panel has an icon row on top (Listen, Speak, Ask here, Clear highlight, New chat, Settings; hover an icon for its tooltip), then the input row, the guide and the newest answer. Older messages are in **History**, and the session, memory and totals in **Details**: both start closed.
2. The addon sends the question and a context snapshot (mode, active object, selection details, select mode, editor, Properties tab, recent operators, the area under the mouse, the right-clicked button or tool) to the core: one JSON line on stdin of the child process `copilot-cli serve --stdio` (protocol 2, [docs/v2.md](docs/v2.md)).
3. The core's keyword router answers common questions (50 intents: extrude, bevel, loop cut, modifiers, materials, UV unwrap, ...) in under 1 ms, offline, at $0. It also knows beginner words ("make the top smaller", "make it pointy", "give it a color"). It answers only when exactly one intent matches and the question names no other target (view, camera, modifier, ...); mixed questions go to the LLM. A right-click on a toolbar tool is answered by the router too.
4. Every answer with 2 or more steps shows them as short numbered steps with key caps ("1/3 how do I select a face?") and Back and Next buttons. The cycle button at the right of that row switches the view: **Step** (one step at a time, the default), **List** (all steps, the current one marked) or **Both**; hover it to see the next view. Some answers are guides, with a **Stop guide** button too: a guide step moves on by itself when Blender shows that it is done (for example Edit Mode is on, or one face is selected).
5. Other questions go to the LLM provider chosen in **Settings** ([Providers](#llm-providers): xAI, Anthropic or OpenAI), with the last turns of the conversation (8 turns, 1,200 tokens, RAM only; **New chat** clears them). A follow-up such as "and in Edit Mode?" goes to the LLM with that history. The panel shows the source, latency, tokens and cost of each answer (no dollar value for a subscription answer), and **Details** shows a session total per provider. Without a key for the chosen provider, the core answers at once with the key help and a "Did you mean" for a near shortcut answer.
6. The addon shows where to act: a pulsing key label and ring at the selection centre in the viewport, an outline of a region (toolbar, header, sidebar, Properties tab column) with an optional key label, an outline of the area you asked about, a status-bar hint, and a **Show me** button that switches the Properties tab. A ring on one button or tab is not possible: Blender's Python API gives no rectangle for it, so the panel adds a line that says where to look.

7. With the speaker toggle on, the system voice reads each answer aloud. The **Stop speech** button next to it (shown while it speaks), a new question or the toggle stops it.

The addon runs no code from the LLM and opens no network socket. The core sends `"store": false` to xAI and OpenAI.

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

1. Make the zip: `python3 scripts/package_addon.py` (Windows: see [Windows](#windows), step 2). It writes `dist/blender_copilot-<version>.zip`.
2. Blender > Edit > Preferences > Add-ons. Open the drop-down arrow at the top right of the add-on list and select **Install from Disk**. Pick the zip. **Blender Copilot** is enabled at once when **Enable on Install** is on (the default); else tick its checkbox.
3. In the addon preferences, set **Core path** to the full path of `copilot-cli` (`copilot-cli.exe` on Windows). Alternatives: set `BLENDER_COPILOT_CORE`, or put the binary in `blender_copilot/bin/` of the installed addon.

The zip is a legacy add-on (one folder `blender_copilot/` with `__init__.py` and `bl_info`), not a Blender 4.2 extension: there is no `blender_manifest.toml`. Blender 4.2 and later install it from disk.

The zip holds no core binary, for two reasons:

- The binary is different for each platform (`copilot-cli` for Linux, `copilot-cli.exe` for Windows).
- Blender's zip install does not keep the Unix execute bit, so a bundled Linux binary does not start.

## Windows

1. Get `copilot-cli.exe`. Build it in PowerShell with the Rust MSVC toolchain (https://rustup.rs) and the Visual Studio C++ build tools:
   ```
   cargo build --release -p copilot-cli
   ```
   The binary is `target\release\copilot-cli.exe`. Copy it to a fixed folder, for example `C:\Tools\blender-copilot\copilot-cli.exe`. A binary built in WSL or Linux does not run on Windows.
2. Make the zip in the repository folder with any Python 3:
   - `py scripts\package_addon.py` (the python.org launcher), or `python scripts\package_addon.py`.
   - With no Python on Windows, use the Python inside Blender: `<Blender folder>\4.5\python\bin\python.exe scripts\package_addon.py`.
   - Or copy `dist\blender_copilot-<version>.zip` from a Linux or WSL build: the zip has the same bytes on all platforms.
3. In Blender 4.2 or later: Edit > Preferences > Add-ons. Open the drop-down arrow at the top right of the add-on list and select **Install from Disk**. Pick the zip and select **Install from Disk**. **Enable on Install** is on by default, so **Blender Copilot** is enabled at once (its checkbox is ticked). Else tick its checkbox.
4. Open the addon preferences (the arrow next to **Blender Copilot**). Set **Core path** to `C:\Tools\blender-copilot\copilot-cli.exe`.
5. Optional, for open questions: set the key of one provider as a user variable ([Providers](#llm-providers)).
   - PowerShell or cmd: `setx XAI_API_KEY "<your key>"` (or `ANTHROPIC_API_KEY`, `OPENAI_API_KEY`).
   - Or: System Properties > Environment Variables > User variables > New.
   - Close and start Blender again: a running Blender does not see a new variable.
6. Close the Preferences window (Blender saves the preferences by itself). Put the mouse on the 3D Viewport and press N: the sidebar opens, often on its **Item** tab. Click the vertical **Copilot** tab at the right edge of the sidebar. Click the text field under the icon row, type a question (for example `how do I extrude?`), press Enter, then click **Send**.
7. Click the gear button at the right of the icon row (**Settings**). Pick the provider and the model. The popup shows for each provider "key set" or "key not set (VARIABLE)" and the `setx` line for a missing key. It never shows a key and has no key field.
8. Optional: voice input and speech, see [Voice](#voice).

### Troubleshooting (Windows)

| Symptom | Cause and fix |
|---|---|
| "Rust core not found: set the Core path in the addon preferences." | Blender cannot start the Core path. The path is empty or wrong (give the full path with `copilot-cli.exe`), or the binary is not a Windows binary (built in WSL). Build it in PowerShell. |
| "Rust core stopped (exit code ...)" | The core started and then stopped. Run `copilot-cli.exe ask "how do I bevel?"` in PowerShell to see its error. If Windows blocked the file, select **Unblock** in the file's Properties. |
| "Core version mismatch: rebuild copilot-cli." | The binary is older than the addon. Build it again from the same checkout as the zip. |
| Shortcut answers work, open questions give "No API key for ..." | The key of the provider chosen in Settings is not set for Blender. Set it with `setx`, then restart Blender. A variable set in WSL is not seen by Windows programs. Settings > **Check again** shows the key state. |
| "Voice input is not ready: ffmpeg was not found ..." | Run `py scripts\fetch_voice.py`, or set the ffmpeg path in Settings. Typing still works. |
| "No microphone: ..." | Allow microphone access: Windows Settings > Privacy & security > Microphone > **Let desktop apps access your microphone**. Or type the device name in Settings > Microphone. |
| "Nothing was heard." | The recording was silent. Speak closer to the microphone, or pick another device in Settings. |
| No **Copilot** tab | The addon is not enabled, or the sidebar is closed. Enable it in Preferences, then press N in the 3D Viewport. |
| No **Install from Disk** in Preferences > Add-ons | It is in the drop-down arrow at the top right of the add-on list. |
| Install from Disk shows an error | Pick the zip itself, not a folder. Do not unzip it first. |

## LLM providers

Open questions go to one of three providers. Pick it in the Copilot panel > gear button (**Settings**), or in Preferences > Add-ons > Blender Copilot. The choice is saved with Blender's preferences; the key is not.

| Provider | Key variable | Models (first is the default) | Price per 1M tokens: input / cached input / output (USD) |
|---|---|---|---|
| xAI (Grok), the default | `XAI_API_KEY` | `grok-4.3`, `grok-4.7` | 1.25 / 0.20 / 2.50; 2.00 / 0.50 / 6.00 |
| Anthropic (Claude) | `ANTHROPIC_API_KEY` | `claude-haiku-5-5`, `claude-sonnet-5-5`, `claude-opus-5-5` | 0.10 / 0.01 / 0.50; 2.00 / 0.10 / 10.00; 4.00 / 0.20 / 20.00 |
| OpenAI | `OPENAI_API_KEY` | `gpt-6-luna`, `gpt-6.1-terra`, `gpt-6.2-sol` | 0.10 / 0.01 / 0.50; 1.00 / 0.05 / 5.00; 2.00 / 0.10 / 10.00 |

- Prices were read on 2026-12-05 and 2026-12-06; the sources are in `crates/copilot-core/src/accounting.rs`. A short answer costs well under $0.01.
- Set a key on Windows with `setx ANTHROPIC_API_KEY "<your key>"`, then restart Blender. On Linux, export it in the shell that starts Blender.
- Settings shows "key set" or "key not set" for each provider, never the value. The core reads the key at each call, never logs or stores it, and its `Debug` output redacts it.
- Without a key for the chosen provider, shortcut answers still work and open questions get the key help at once.
- Each answer shows its provider, latency, tokens and cost. **Details** shows the session total per provider.
- Details: [docs/plan-v2-providers.md](docs/plan-v2-providers.md).

## Voice

**Listen** records the microphone; click it again (**Stop**) and the core transcribes the speech with whisper.cpp on your computer and sends the text as the question. The speaker toggle in the icon row reads the answers aloud with the system voice (Windows SAPI, espeak-ng on Linux, `say` on macOS). No audio leaves the computer. Both are optional: without the tools, the panel shows what is missing and typing still works.

Windows steps:

1. Download the voice tools (about 280 MB) with any Python 3 in the repository folder: `py scripts\fetch_voice.py`. It downloads whisper.cpp `b5907`, the `base.en` model and ffmpeg 9.1, checks each SHA-256 and puts them in `%LOCALAPPDATA%\blender-copilot\voice`, where the core looks. `--model tiny.en` is faster (78 MB), `--model small.en` is better (488 MB); pick the same model in Settings.
2. Allow the microphone: Windows Settings > Privacy & security > Microphone > turn on **Microphone access** and **Let desktop apps access your microphone**.
3. In the Copilot panel, click the gear button (**Settings**). **Voice input** must say "ready (whisper.cpp)" and **Voice output** "ready (Windows SAPI)"; click **Check again** after a change. Optional: type the microphone name (empty: the first one), the language (`en`, or `auto`), the longest recording (default 30 s, at most 60 s), the voice (the **Voice** drop-down: System default first, then the installed voices; the refresh button reads the list again and the speaker button speaks a test sentence) and the rate (-10 to 10). If the chosen voice is gone, the system default speaks and Details and Settings say so.
4. Click **Listen**, ask the question aloud, click **Stop**. The text shows as your question, then the answer.
5. Turn on the speaker toggle to hear the answers.

Linux: `sudo apt install ffmpeg espeak-ng`, then `python3 scripts/fetch_voice.py` (whisper.cpp and the model into `~/.local/share/blender-copilot/voice`).

Tools are looked up in this order: the path in Settings, the voice folder (`BLENDER_COPILOT_VOICE_DIR`, else the platform folder above), then `PATH`.

Script-driven checks without a microphone (file input mode): `copilot-cli transcribe answer.wav` prints the transcript line, and `copilot-cli speak --out answer.wav "text"` writes the speech to a WAV file. Details: [docs/plan-v2-voice-ux.md](docs/plan-v2-voice-ux.md).

## 3. Environment

| Variable | Use | Required |
|---|---|---|
| `XAI_API_KEY`, `ANTHROPIC_API_KEY`, `OPENAI_API_KEY` | The key of each LLM provider for open questions | No: without it, shortcut answers still work |
| `BLENDER_COPILOT_CORE` | Path of `copilot-cli` when the Core path preference is empty | No |
| `BLENDER_COPILOT_PROVIDER` | Provider for asks without a provider (the CLI `ask` command): `xai` (default), `anthropic`, `openai` | No |
| `BLENDER_COPILOT_MODEL` | Model for asks without a model (default: the provider's first model) | No |
| `BLENDER_COPILOT_VOICE_DIR` | Folder of the voice tools and models | No |

- Never put a key in a file in this repository. `.gitignore` ignores `.env`, `*.env` and `.voice/`.
- The core reads the key at each call and never logs it (`Debug` redacts it).
- On Windows, set a user variable (`setx XAI_API_KEY "<key>"` or System Properties > Environment Variables), then restart Blender. A variable set in a WSL shell is not seen by a Blender started from Windows.

## 4. Gate

```
cargo fmt --all -- --check && cargo clippy --all-targets -- -D warnings && cargo test --all && python3 -m unittest discover -s tests
```

The tests use no network, no Blender, no microphone and no voice tools: the LLM clients use a fake transport, the voice tests check command lines as data and use small fake tool scripts, and the addon tests use a fake core script and fake contexts.

## 5. Smoke test in a real Blender (Linux or WSL)

The gate uses no Blender. This test runs the addon zip in a portable Blender, with no system install and no root.

1. Get Blender 4.5 LTS: `scripts/fetch_blender.sh` (optional argument: the version, default `4.5.17`).
   - It downloads the official Linux x64 tarball from download.blender.org into `.blender/` (gitignored).
   - It checks the SHA256 against the official `.sha256` file and stops on a mismatch.
   - When libSM or libICE is missing (minimal Ubuntu or WSL), it gets them with `apt-get download` into `.blender/deps/`, without root.
2. Run `scripts/smoke.sh`. It builds the release core, makes the zip and runs `scripts/smoke_blender.py` in `blender --background --factory-startup`.
   - Blender gets a temporary user folder (`BLENDER_USER_RESOURCES`, `BLENDER_USER_SCRIPTS`, `BLENDER_USER_CONFIG`). Your real Blender config is not touched.
   - It prints one PASS or FAIL line per check and exits 1 when a check fails.
   - With no Blender in `.blender/`, it prints `SKIP` and exits 0. Set `BLENDER=<path>` to use another Blender.
   - The LLM check runs only when `XAI_API_KEY` is set. Else it prints `LLM skipped: XAI_API_KEY not set`.

The checks: zip install, enable, registration (operators, panel, preferences), Core path, panel `draw()` with a layout that checks each property, operator and icon name, the context snapshot (Object Mode and Edit Mode on the default cube), a router answer through `copilot-cli`, the viewport and Properties tab highlights, **Show me**, disable, and enable again.

## Code rules

The Rust code follows the [Google Rust style guide](https://google.github.io/styleguide/rustguide.html) (rustfmt, clippy, docs on public items). Two project rules are stricter than the guide:

- `#![forbid(unsafe_code)]` in both crates.
- No `unwrap`/`expect` in non-test code of `copilot-core` (`clippy::unwrap_used` and `clippy::expect_used` are denied).

## Limits of the PoC

- The automatic test runs Blender 4.5 LTS in background mode only (section 5). Background mode has no GPU, so the draw callbacks of the highlights (key label, ring, outline) do not run there. They were checked by hand in the GUI Blender 4.5.17 on Windows: [docs/validation/windows-validation.md](docs/validation/windows-validation.md).
- The cost assumes that xAI's `output_tokens` includes the reasoning tokens (as in the OpenAI-compatible Responses API). Check one real reply.
- Voice: the smoke test checks the messages without voice tools. A real SAPI-to-whisper round trip was run by hand on Windows (`speak --out`, then `transcribe` with `tiny.en`: 424 ms). Recording from a real microphone needs a GUI session.
- Out of scope: screenshots to a vision model, exact rings on single buttons, embeddings, an extension manifest.
