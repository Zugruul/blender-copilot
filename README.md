# blender-copilot

A Blender learning copilot: investigation, preview and a small PoC (local only).

API keys come from the environment only (for example XAI_API_KEY). Never commit them.

- Investigation (state, highlighting, chat, System 1 / LLM split, cost, prior art): [docs/investigation.md](docs/investigation.md).
- PoC: a Rust core (`crates/`) and a thin Python addon for Blender 4.2+ (`addon/blender_copilot`).

## How it works

1. You type a question in the 3D Viewport sidebar (N) > **Copilot** tab, or press **Alt+F1** over any editor (**Ask here**), or right-click a button and pick **Ask Copilot about this**.
2. The addon sends the question and a context snapshot (mode, active object, selection details, select mode, editor, Properties tab, recent operators, the area under the mouse, the right-clicked button or tool) to the core: one JSON line on stdin of the child process `copilot-cli serve --stdio` (protocol 2, [docs/v2.md](docs/v2.md)).
3. The core's keyword router answers common questions (45 intents: extrude, bevel, loop cut, modifiers, materials, UV unwrap, ...) in under 1 ms, offline, at $0. It also knows beginner words ("make the top smaller", "make it pointy", "give it a color"). It answers only when exactly one intent matches and the question names no other target (view, camera, modifier, ...); mixed questions go to the LLM. A right-click on a toolbar tool is answered by the router too.
4. Some answers are guides: "Step 1 of 3" with **Back**, **Next** and **Stop guide**. A step moves on by itself when Blender shows that it is done (for example Edit Mode is on, or one face is selected).
5. Other questions go to the xAI Responses API (`grok-4.3` by default), with the last turns of the conversation (8 turns, 1,200 tokens, RAM only; **New chat** clears them). A follow-up such as "and in Edit Mode?" goes to the LLM with that history. The panel shows the source, latency, tokens and cost of each answer.
6. The addon shows where to act: a pulsing key label and ring at the selection centre in the viewport, an outline of a region (toolbar, header, sidebar, Properties tab column) with an optional key label, an outline of the area you asked about, a status-bar hint, and a **Show me** button that switches the Properties tab. A ring on one button or tab is not possible: Blender's Python API gives no rectangle for it, so the panel adds a line that says where to look.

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
5. Optional, for open questions: set `XAI_API_KEY` as a user variable.
   - PowerShell or cmd: `setx XAI_API_KEY "<your key>"`.
   - Or: System Properties > Environment Variables > User variables > New.
   - Close and start Blender again: a running Blender does not see a new variable.
6. Close the Preferences window (Blender saves the preferences by itself). Put the mouse on the 3D Viewport and press N: the sidebar opens, often on its **Item** tab. Click the vertical **Copilot** tab at the right edge of the sidebar. Click the text field, type a question (for example `how do I extrude?`), press Enter, then click the play button.

### Troubleshooting (Windows)

| Symptom | Cause and fix |
|---|---|
| "Rust core not found: set the Core path in the addon preferences." | Blender cannot start the Core path. The path is empty or wrong (give the full path with `copilot-cli.exe`), or the binary is not a Windows binary (built in WSL). Build it in PowerShell. |
| "Rust core stopped (exit code ...)" | The core started and then stopped. Run `copilot-cli.exe ask "how do I bevel?"` in PowerShell to see its error. If Windows blocked the file, select **Unblock** in the file's Properties. |
| "Core version mismatch: rebuild copilot-cli." | The binary is older than the addon. Build it again from the same checkout as the zip. |
| Shortcut answers work, open questions give an error | `XAI_API_KEY` is not set for Blender. Set it with `setx`, then restart Blender. A variable set in WSL is not seen by Windows programs. |
| No **Copilot** tab | The addon is not enabled, or the sidebar is closed. Enable it in Preferences, then press N in the 3D Viewport. |
| No **Install from Disk** in Preferences > Add-ons | It is in the drop-down arrow at the top right of the add-on list. |
| Install from Disk shows an error | Pick the zip itself, not a folder. Do not unzip it first. |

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
- Out of scope: voice, screenshots to a vision model, exact rings on single buttons, embeddings, an extension manifest.
