# Investigation: Blender learning copilot

Date: 2026-12-05. This is section A of the approved plan. The HTML preview of the design is at `/mnt/g/Dev/blender-copilot-preview.html` (outside the repository).

### A.1 Observing Blender state (bpy addon)

| What | API | Note |
|---|---|---|
| Mode | `bpy.context.mode` (`OBJECT`, `EDIT_MESH`, `SCULPT`, …) | Main signal for which shortcut is valid. |
| Active object, selection | `context.active_object`, `context.selected_objects` | Count and type (`MESH`, `CAMERA`, …). |
| Editor under the cursor / active | `context.area.type`, `context.area.ui_type`, `context.region.type`, `context.space_data` | In a panel `draw()` the context is the panel's own area (the 3D viewport). Area rects: `area.x/y/width/height`. |
| Properties tab | `SpaceProperties.context` enum | Identifiers read from Blender source `rna_space.cc` (`buttons_context_items`): TOOL, RENDER, OUTPUT, SCENE, VIEW_LAYER, COMPOSITOR, WORLD, COLLECTION, OBJECT, CONSTRAINT, MODIFIER, DATA, BONE, BONE_CONSTRAINT, MATERIAL, TEXTURE, PARTICLES, PHYSICS, SHADERFX, STRIP, STRIP_MODIFIER. The addon can set it: "switch to the Modifier tab for me". |
| Operator history | `context.window_manager.operators` | Holds recent registered operators (those with the REGISTER flag). Gives "last op" for the snapshot. |
| Info reports | Info editor reports | Readable only indirectly (copy from the Info editor); out of scope for the PoC. |
| Screenshot | `bpy.ops.screen.screenshot_area(filepath=…)`, `bpy.ops.screen.screenshot(filepath=…)` | Confirmed in Blender source `screendump.cc`: `SCREEN_OT_screenshot_area` "Capture a picture of an editor" (flag `OPTYPE_DEPENDS_ON_CURSOR`), `SCREEN_OT_screenshot` "Capture a picture of the whole Blender window"; both use a `filepath` property. Used by Blender's own doc tooling (`generate_node_screenshots.py`, 4.3). A screenshot can go to a vision model later; not in the PoC (cost and privacy). |

Sources: Blender source on GitHub ([rna_space.cc](https://github.com/blender/blender/blob/main/source/blender/makesrna/intern/rna_space.cc), [screendump.cc](https://github.com/blender/blender/blob/main/source/blender/editors/screen/screendump.cc)); [Debian blender-doc 4.3 generate_node_screenshots.py](https://sources.debian.org/src/blender-doc/4.3-1/tools/utils_maintenance/generate_node_screenshots.py). docs.blender.org returned HTTP 403 to automated fetches, so the `Context`, `Area`, `WindowManager` rows come from the known API and must be checked in the Blender Python console (section C).

### A.2 Highlighting UI

| Option | Reaches | Limits | Verdict |
|---|---|---|---|
| **In-Blender gpu draw handler** (`bpy.types.SpaceView3D.draw_handler_add(fn, args, 'WINDOW', 'POST_PIXEL')`; other `Space*` types have the same method) | 3D viewport content (project a 3D point with `bpy_extras.view3d_utils.location_3d_to_region_2d`), any editor region in its own pixel space (an outline around a whole region such as the N panel `UI` region or the Properties `NAVIGATION_BAR`), text with `blf`. | Python cannot get the rectangle of one button (header button, N-panel field) or one Properties tab. A per-tab position could only be estimated from tab order, region size and UI scale: not proven, so not in the PoC. Handlers must be removed on unregister (`draw_handler_remove`). | **PoC choice:** key label, selection-centre ring, region outline. |
| Status bar text | `context.workspace.status_text_set(text)` (clear with `None`) | One line of text only. | PoC: the hint line. |
| In-Blender "act for the user" | Set `SpaceProperties.context = 'MODIFIER'`, set `area.ui_type`, open the N panel. | Changes state; the copilot must say what it did. | PoC: offered as a button "Show me". |
| External transparent always-on-top window (Windows) | Any pixel on the screen, also menus and popups. | Needs the Blender window position plus area coordinates (`window.x/y` + `area.x/y`; DPI scale); separate process and GUI toolkit; click-through windows are OS specific. | Later, if exact button rings matter. |

Sources: [Blender gpu module docs 4.2](https://docs.blender.org/api/4.2/gpu.html) (draw handler pattern, `'WINDOW'` with `'POST_VIEW'`/`'POST_PIXEL'`; the 4.0 page warns handlers are hard to remove without unregistering), [community gpu examples gist](https://gist.github.com/p2or/78daaee234a26f7984f7b447bbf04435) (add/remove handler in a modal operator).

### A.3 Chat: text and voice

- **Text (PoC):** a `StringProperty` on the window manager plus an Ask operator in an N-panel tab "Copilot". The answer goes into the panel as wrapped labels.
- **No UI freeze:** the LLM call takes seconds, and Blender runs addon Python on its UI thread. So the Ask operator only writes one request line and returns. A reader thread reads the core's stdout line by line and puts each parsed reply on a `queue.Queue`. A `bpy.app.timers` callback (every 0.1 s while requests are pending) drains the queue, updates the chat and tags the N-panel for redraw. bpy is not thread safe, so only the timer callback touches bpy. Full state list: section B.3a.
- **Voice (later, local):** push-to-talk records audio, then local speech-to-text, then the text path. Options: [faster-whisper](https://github.com/SYSTRAN/faster-whisper) (`device="cpu", compute_type="int8"`, better accuracy, ~0.5–2 s for a short phrase on CPU per community reports) or [Vosk](https://alphacephei.com/vosk/) (Kaldi based, lighter, lower latency, lower accuracy: ~8–12 % WER cited for the small English model). Sources: [sinologic Vosk vs Whisper 2026](https://www.sinologic.net/?p=21859), [faster-whisper local guide](https://dev.to/mupromax/how-to-run-whisper-locally-for-real-time-speech-to-text-faster-whisper-35df), [Picovoice STT latency](https://picovoice.ai/blog/speech-to-text-latency/). Numbers are not measured here. Audio capture inside Blender's Python needs extra packages; a separate STT helper process is cleaner. Not in the PoC.

### A.4 System 1 / LLM split

- **System 1 (Rust core):** normalize the question (lowercase, strip punctuation), score keywords and synonyms per intent, check the mode precondition (for example extrude needs `EDIT_MESH`). A confident hit returns keys, short steps and a highlight target. The router answers only when exactly one intent matches (a match inside a longer phrase of another intent does not count) and no target word such as view, camera or modifier lies outside the matched phrase; otherwise the LLM answers. A hit with a wrong mode returns "first press Tab to enter Edit Mode" for a mesh, or "select a mesh object first" without one; mesh tools in other edit modes go to the LLM. An embedding router is a later step; ~20 intents do not need it.
- **LLM fallback:** called when the router gives no single confident intent. The prompt holds a short system message ("Blender 4.x tutor; short steps; name the editor, tab and key; end with a JSON line `{"highlight": …}`"), the context snapshot (~150 tokens) and the question.
- **Highlight contract:** both paths return the same `Highlight` value: `Key{keys}`, `ViewportPoint{keys}` (a ring at the selection centre plus a key label), `PropertiesTab{tab}`, `Editor{area_type}` or `None`.

### A.5 Latency and cost per question

xAI prices, per 1M tokens, from the official models page (`docs.x.ai/docs/models` redirects to [docs.grok.com/docs/models](https://docs.grok.com/docs/models)), read 2026-12-05 (no "as of" date on the page):

| Model | Context | Input | Cached input | Output |
|---|---|---|---|---|
| grok-4.7 (< 200k prompt) | 500k | $2.00 | $0.50 | $6.00 |
| grok-4.3 (< 200k prompt) | 1M | $1.25 | $0.20 | $2.50 |

API facts from [docs.grok.com quickstart](https://docs.grok.com/developers/quickstart) and [generate-text guide](https://docs.grok.com/developers/model-capabilities/text/generate-text): base URL `https://api.x.ai/v1`; the preferred endpoint is `POST /v1/responses` ("The Responses API is the preferred way of interacting with our models via API."); header `Authorization: Bearer $XAI_API_KEY`; body `{"model": "...", "input": [{"role": "user", "content": "..."}]}`; stored responses kept 30 days unless `"store": false`. grok-4.7 accepts text and image input.

| Path | Latency | Cost per question |
|---|---|---|
| System 1 router | < 1 ms in the core; ~1–10 ms round trip addon ↔ core (estimate) | $0 |
| LLM, grok-4.3 | ~1–4 s (estimate; the PoC measures it) | 1,000 in × $1.25/1M + 250 out × $2.50/1M ≈ **$0.0019**; the page documents no reasoning output for it (if it is billed, the PoC accounting shows it) |
| LLM, grok-4.7 | ~1–4 s (estimate) | 1,000 × $2/1M + 250 × $6/1M ≈ $0.0035 **plus reasoning tokens**, billed as output: the models page says grok-4.7 on the Responses API "always returns `reasoning.encrypted_content`", so it always reasons. With 1,000 reasoning tokens: 1,000 × $2/1M + 1,250 × $6/1M ≈ **$0.0095**. Range ~$0.0035–0.01. |
| Voice add-on | + ~0.5–1.5 s local STT | $0 |

100 LLM questions per learning session ≈ $0.19 (grok-4.3) or up to ~$1 (grok-4.7 with reasoning). Left out of the estimate: cached input ($0.20 / $0.50 per 1M) lowers the cost of the repeated system prompt; images are not sent in the PoC; the ≥ 200k-token price tier is never reached. The PoC reads `usage` from each reply (input, output and reasoning tokens) and shows the real cost. The PoC sends `"store": false`.

### A.6 Prior art

All pages read on 2026-12-05.

| Tool | What it does | How it reads Blender state | Acts or teaches | Cost model | What this copilot takes or does differently |
|---|---|---|---|---|---|
| Blender's own help (tooltips, F3 menu search, Info editor) | Button name, shortcut and Python path; search runs any operator by name | Built in | Teaches (passive) | Free | Takes: shortcut and operator names as router vocabulary. Adds: answers to "how do I…" and where to act. Source: Blender itself (not re-read). |
| [BlenderMCP](https://github.com/ahujasid/blender-mcp) | MCP server + addon so any LLM controls Blender; asset import and model generation | Addon runs a TCP socket server (README: no authentication); `get_scene_info`, viewport screenshots, `execute_blender_code` | Acts | Open source (GPL-3.0; MIT up to 2.3.4); own LLM key; extra services own keys | Takes: addon ↔ local process split. Differs: teaches, runs no generated code, no open socket. |
| [LLM Blender Agent](https://github.com/saofund/LLM-Blender-Agent) | Function-calling agent (Claude, DeepSeek, GLM-4, …), Gradio web UI; builds on the BlenderMCP addon | Through BlenderMCP | Acts | Open source (README says MIT, sidebar says Apache-2.0); own key in config.json | Differs: stays in Blender's UI; one provider, cheap default model. |
| [blenderLLM](https://github.com/rt23-dev/blenderLLM) | Text-to-3D: planning agent + code agent write bpy code that runs | Sends only the prompt | Acts | Free addon; user pays Anthropic | Differs: sends a context snapshot, never runs code. |
| [blender-llm-addin](https://github.com/mac999/blender-llm-addin) | N-panel prompt → generated script runs, with retries | Does not read the scene | Acts | Free (MIT); OpenAI key or local Ollama | Takes: N-panel form. Differs: answers and highlights instead of scripts. |
| [Chat Companion](https://superhivemarket.com/products/chat-companion) | LLM chat, right-click UI help, code completion, text-to-speech; Ollama, LM Studio, OpenAI, Gemini, Claude | No automatic scene reading; runs code from answers on request | Mostly teaches | $1 (OpenAI only) or $19.90 full; cloud models need own key | Takes: right-click "explain this" for later. Differs: offline router, context snapshot, highlights, cost per question. |
| [BuddyCode GPT](https://superhivemarket.com/products/buddycode-gpt-a-powerful-coding-companion) | Coding helper in the Text Editor; LM Studio, Ollama, Gemini | No scene reading | Teaches scripting | $10; free version LM Studio only | Differs: modelling help, not scripting. |
| ["Suzanne" thesis add-on](https://allegheny-computer-science-600610-25-26.github.io/senior-comprehensive-project-journal-and-chapters-KevenDuverglas/thesis/) | N-panel tutor: short steps, status feedback, optional voice | Prompt, recent turns, last 100 lines of Info history; "does not introspect the full scene graph" | Teaches; "No autonomous execution" | Appears free; own OpenAI key; Blender 5.0+ | Closest. Takes: teach-don't-act, Info history as context. Adds: System 1 router, highlights, Blender 4.2+. |

Gap this project fills: a context-aware tutor that answers common questions instantly offline, shows where to act, and keeps cost per question visible. Most prior art automates instead of teaching.
