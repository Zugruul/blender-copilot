# Windows validation of blender-copilot

## TL;DR

- Platform: Windows 11 (build 26100), display scale 150 %, screen 3440x1440. Portable Blender 4.5.17 LTS (official zip, SHA256 checked). `copilot-cli.exe` built on Windows with the Rust MSVC toolchain.
- XAI_API_KEY was not set. All answers came from the router, or were the no-key message.
- Result: all 8 steps pass on the fixed build.
- 3 bugs were found and fixed (test first):
  1. The panel cut long answers in the middle on a 150 % Windows display.
  2. The router had no intent for "make the cube smoother". The question went to the LLM.
  3. A zip made on Windows had other bytes than a zip made on Linux.
- 4 README steps were wrong or unclear. The README is fixed.
- Newbie demo (a low-poly jewel from the default cube, video recorded): the router answered 5 of 18 beginner questions; 13 got the no-key message; 11 steps were off-copilot. The jewel was finished. 8 findings for v2 are in [v2-findings.md](v2-findings.md).
- Newbie demo v2 (same jewel, v2 build, Claude Code subscription backend, no API key, voice in and out, video with sound): the router answered 15 of 16 voice questions, the LLM 1; no no-key message; no off-copilot step; 4 steps followed in part. 8 findings for v3 are in [v3-findings.md](v3-findings.md).

## How the steps were done

- All GUI steps used real user input: mouse clicks and key presses through user32 and SendKeys, from `scripts/validation/win_gui.ps1`. No step used a Blender startup script.
- The screenshots are of the real Blender window (System.Drawing CopyFromScreen), downscaled to 1720 px wide.
- Blender ran with its own user folder (`BLENDER_USER_RESOURCES`, `BLENDER_USER_SCRIPTS`, `BLENDER_USER_CONFIG` under the gitignored `.blender/winval/user`), from `scripts/validation/start_blender.ps1`. The real Blender config of the Windows user was not touched.
- The Core path was `G:\Dev\blender-copilot\.blender\win-cli\copilot-cli.exe`, not `C:\Tools\blender-copilot\`. Reason: the validation writes nothing outside the repository.
- The first run found bugs 1 and 2. After the fixes, the binary and the zip were built again, and steps 1 to 8 were done again in a fresh Blender user folder. The table shows the second run. The screenshots named `before-fix` are from the first run.

## Steps

| Step | How done | Result | Screenshot | Notes |
|---|---|---|---|---|
| 1. Blender starts (GUI, default scene) | Real input: started `blender.exe` from the extracted zip | Pass | [01](01-blender-starts.png) | A fresh user folder shows Quick Setup first. Continue, then Esc closes the splash. |
| 2. Install the zip from disk and enable the addon | Real input: Edit > Preferences > Add-ons > drop-down arrow > Install from Disk, typed the folder in the file browser, picked the zip | Pass | [02a](02a-install-from-disk-menu.png), [02b](02b-pick-zip.png), [02](02-addon-installed-enabled.png) | **Install from Disk** is in a drop-down at the top right; the README did not say so. **Enable on Install** is on by default, so the addon was enabled at once. |
| 3. Set the Core path to `copilot-cli.exe` | Real input: expanded the addon, clicked the Core path field, typed the path, Enter | Pass | [03](03-core-path.png) | |
| 4. Open the N-panel Copilot tab | Real input: mouse on the viewport, N, clicked the vertical **Copilot** tab | Pass | [04](04-copilot-tab.png) | The sidebar opened on its **Item** tab first. |
| 5. Scenario 1: Edit Mode, "how do I extrude?" | Real input: Tab, typed the question, Enter, clicked play | Pass (after fix of bug 1) | [05](05-scenario1-extrude.png), before fix: [05](05-before-fix-scenario1-text-cut.png) | Router, 0.1 ms, $0. Answer names E. Ring at the selection centre, **E** label in the viewport, status bar "Copilot: press E". Before the fix the answer showed as "Extrude: press E. ...ress E, move the". |
| 6. Scenario 2: "make the cube smoother" | Real input: Tab to Object Mode, typed the question, clicked play, clicked **Show me** | Pass (after fix of bug 2) | [06](06-scenario2-smoother.png), [06b](06b-scenario2-show-me.png), before fix: [06](06-before-fix-scenario2-no-intent.png) | Router: Subdivision Surface in the Modifier tab. Orange outline on the Properties tab column, status bar "Copilot: Properties editor > Modifier tab (wrench)". **Show me** switched to the Modifier tab. Before the fix: no-key message, cut in the middle. |
| 7. Scenario 3: "how do I bevel the edges?" | Real input: Tab to Edit Mode, typed the question, clicked play | Pass | [07](07-scenario3-bevel.png) | Router. Answer names Ctrl+B. Ring, **Ctrl + B** label, status bar "Copilot: press Ctrl + B". |
| 8. No XAI_API_KEY: an LLM question, then a router question | Real input: typed "why does my normal map look inverted in Eevee?", then "how do I add a loop cut?" | Pass | [08](08-no-key-and-router.png) | Message: "Set XAI_API_KEY to enable open questions. Shortcut answers still work." The router still answered the loop cut (Ctrl+R, label and status bar). |

## Bugs and fixes

| Bug | Cause | Test commit | Fix commit |
|---|---|---|---|
| 1. The panel cut long answers in the middle ("…ress E") on a 150 % Windows display. The no-key message lost its key words too. | `panel.py` divided the sidebar width by `preferences.view.ui_scale` (the Resolution Scale only, 1.0). It ignored the OS display scale, so the lines were too long and Blender cut them. | 47b00fd | ac22433: new `panel_wrap_width()` uses `preferences.system.ui_scale` (Resolution Scale times OS DPI) and keeps room for the box and the icon. |
| 2. "make the cube smoother" had no router intent. With no key it gave the no-key message; with a key it needed a paid LLM call. | No intent for "smooth" / "smoother" / "subdivision surface". | 1681e57, 18740a4 | 2580b81: new `subdivision_surface` intent (any mode) with the Modifier tab highlight. 86e888c (after review): the intent has no bare "smooth" or "smoothen", and "shade", "shading", "normal(s)" and "brush(es)" stop it, so "shade it smooth", "smooth normals", "smooth vertices" and "smooth brush" do not get a Subdivision Surface answer. |
| 3. A zip made on Windows had other bytes than a zip made on Linux. The README says the zip is the same on all platforms. | `zipfile.ZipInfo` sets `create_system` from the host (0 on Windows, 3 on Unix). | e5aa13e | e45be98: `create_system = 3` for each entry. The Windows build and the WSL build now have the same SHA256. |

## README fixes

1. `py scripts\package_addon.py` failed: this Windows had no `py` launcher, and the pyenv-win `python` had no version set. The README now also gives `python`, and the Python inside Blender (`<Blender folder>\4.5\python\bin\python.exe`). That last one worked.
2. "Edit > Preferences > Add-ons > Install from Disk": **Install from Disk** is in the drop-down arrow at the top right of the add-on list. The README now says so, also in the troubleshooting table.
3. "Enable **Blender Copilot**": the addon is enabled at once, because **Enable on Install** is on by default. The README now says so.
4. "press N. Open the **Copilot** tab": the sidebar opens on another tab. The README now says to put the mouse on the viewport, and to click the vertical **Copilot** tab at the right edge of the sidebar. It also says to close Preferences first.
5. "Limits of the PoC" now says that the highlights were checked by hand in a GUI Blender on Windows.

## Seen, not changed

- The router answers repeat the key ("Extrude: press E. Select faces or edges, press E, …"). This is not wrong, but it uses panel space.
- The no-key message does not say how to set the key on Windows (`setx`, then restart Blender). The README troubleshooting table says it.

## Newbie demo

A learner builds a low-poly jewel from the default cube in the GUI Blender on Windows. Before each step the learner asks the Copilot panel in plain beginner words, then does only what the copilot says. A step that the copilot could not answer is marked **off-copilot**: the learner then used a menu, a button or a tooltip that a beginner can find alone.

- Video: [newbie-jewel-demo.mp4](newbie-jewel-demo.mp4), 13:20, 1920x770 (the Blender window is 3440x1379, scaled to 1920 wide), 30 fps (constant; gdigrab caught about 20 fps, ffmpeg repeats frames), H.264 yuv420p, CRF 30, 8.2 MB. Recorded with a portable ffmpeg 9.1 (gyan.dev essentials build, SHA256 checked against the published `.sha256`) in the gitignored `.blender/tools/`.
- Two parts of the video are a grey screen: 10:58–11:54 and 12:36–13:07. There the Blender file browser opened on the Windows user's Documents folder and showed private file names. The steps in those parts were: open the render window, Image > Save As, type the folder (first part), and File > Save, type the folder (second part).
- Final file: [newbie-jewel.blend](newbie-jewel.blend) (9 vertices, 9 faces). Blender on Windows writes its default folder `C:\Users\<name>\Documents` into each .blend; the name was masked with `x` of the same length (`scripts/validation/redact_home.py`), and the file was checked to load.
- Render: [newbie-jewel.png](newbie-jewel.png), Eevee, 1280x720, blue Base Color.
- Input: all real mouse and keyboard input (`scripts/validation/win_gui.ps1`). No script changed the scene.
- Timestamps are video times (mm:ss, ±2 s).
- XAI_API_KEY was not set. Result: the router answered 5 of 18 questions; 13 got the no-key message; 11 steps were off-copilot.

| # | Time | Question | Copilot answer (short) | Source | Followed? | Worked? |
|---|---|---|---|---|---|---|
| 1 | 00:24 | how do I change the shape of the cube? | No-key message ([shot](demo/d01.png)) | no-key | Off-copilot: header mode menu > Edit Mode (00:40) | Yes |
| 2 | 00:51 | how do I look at it from the front? | No-key message | no-key | Off-copilot: View > Viewpoint > Front (01:06) | Yes |
| 3 | 01:27 | how do I cut a ring around the middle? | No-key message | no-key | Off-copilot: hover the toolbar to read the tool name "Loop Cut" (01:46) | Yes (name found) |
| 4 | 01:56 | how do I make a loop cut? | Loop cut: press Ctrl+R, hover an edge, click, slide, click. Label **Ctrl + R** ([shot](demo/d04.png)) | router | Yes: Ctrl+R on the side edge, click, click (02:14) | Yes |
| 5 | 02:38 | how do I make the middle ring bigger? | No-key message | no-key | No; asked again in other words | – |
| 6 | 02:54 | how do I resize it? | Scale: press S, move the mouse, type a number for an exact factor. Label **S** | router | Yes: S, 1.5, Enter (03:10) | Yes: the girdle is wider |
| 7 | 03:24 | how do I pick only the bottom corners? | No-key message | no-key | Off-copilot: X-ray button, box drag around the bottom corners (03:42) | Yes |
| 8 | 04:21 | how do I make it pointy at the bottom? | No-key message | no-key | No; asked again with "merge" (a Mesh menu word) | – |
| 9 | 04:37 | how do I merge these corners into one point? | Merge vertices: press M, pick At Center. Ring on the bottom corners, label **M** ([shot](demo/d09.png)) | router | Yes: M > At Center (04:53) | Yes: the bottom is a point |
| 10 | 05:17 | how do I move the point down? | Move (grab): press G, press X, Y or Z to lock an axis. Label **G** | router | Yes: G, Z, -0.6, Enter (05:34) | Yes (the first try moved 0 because of a helper input error, not the copilot) |
| 11 | 06:09 | how do I select the top? | No-key message | no-key | Off-copilot: box drag around the top corners (06:25) | Yes |
| 12 | 06:27 | how do I make the top smaller? | No-key message ([shot](demo/d12.png)) | no-key | Used the earlier copilot answer of Q6: S, 0.6, Enter (06:44) | Yes: the crown table is smaller |
| 13 | 06:59 | how do I leave edit mode? | Switch between Object Mode and Edit Mode: press Tab. Label **Tab** | router | Yes: Tab (07:16). Off-copilot: X-ray button off | Yes |
| 14 | 07:20 | how do I make the faces look flat? | No-key message | no-key | Off-copilot: Object > Shade Flat (07:36) | Yes |
| 15 | 07:48 | how do I give it a color? | No-key message | no-key | Off-copilot: Material tab > Base Color, Hex 1E6FE8 (08:05) | Yes |
| 16 | 08:41 | how do I take a picture of my gem? | No-key message | no-key | Off-copilot: Output tab 1280x720, Render > Render Image (08:58) | Yes |
| 17 | 10:40 | how do I save the picture? | No-key message | no-key | Off-copilot: F11, Image > Save As (11:00, grey part) | Yes |
| 18 | 12:21 | how do I save my work? | No-key message | no-key | Off-copilot: File > Save, Ctrl+S (12:41, grey part) | Yes |

End state: [final screenshot](demo/d19-final.png) and [render](newbie-jewel.png).

### Findings for v2

The full list, with evidence and suggested fixes, is in [v2-findings.md](v2-findings.md). Short form:

1. F1: the router needs the phrase words next to each other: "make the top smaller" (06:27) and "make the middle ring bigger" (02:38) missed "make smaller" / "make bigger".
2. F2: no beginner words for existing intents: "change the shape" (00:24), "cut a ring" (01:27), "pointy" (04:21).
3. F3: missing intents: front view, select a part, shade flat, material color, render, save render, save file (00:51 to 12:21).
4. F4: with no key, a missed question gets only the no-key message (13 of 18), and no "did you mean".
5. F5: Edit Mode answers say "select" but not how.
6. F6: the 8 s highlight is gone before the step is done (04:53).
7. F7: answers repeat the key ("press S. Press S").
8. F8: Move answers do not map "down" to Z or tell to type a number (05:17).

## Newbie demo v2

The same jewel from the default cube, on the v2 build (main at 0adeb3f), with the Claude Code subscription backend and voice in and out. Before each step the learner asks by voice, the copilot answers in the panel and speaks the answer, and the learner does only what the copilot says.

- Video: [newbie-jewel-demo-v2.mp4](newbie-jewel-demo-v2.mp4), 17:26, 1920x1080, 30 fps (constant; gdigrab caught about 22 fps, ffmpeg repeats frames), H.264 yuv420p CRF 30, AAC mono 64 kbit/s, 20.1 MB. The Blender window was 2432x1368 (16:9, above the taskbar), recorded at that size and scaled to 1920x1080.
- Sound: the video carries what the speakers played: the learner's question (played from its WAV before each Listen) and the spoken answer (TTS, Windows SAPI, default voice). ffmpeg gdigrab records no sound and this Windows has no "Stereo Mix" device, so [`loopback_rec.ps1`](../../scripts/validation/loopback_rec.ps1) recorded the speakers (WASAPI loopback, 48 kHz). The WAV was put on the video at its measured start (+12.03 s, from the two UTC start times).
- Backend: Settings > Provider Anthropic, Access "Subscription (Claude Code)", Claude Code model haiku, picked at Blender start with `bpy.ops.copilot.use_session(provider="anthropic", access="cli", model="haiku")` ([`demo_session.py`](../../scripts/validation/demo_session.py), given with `blender --python`). Settings showed "Claude Code: signed in (max), 2.1.336" and key status only ("key not set" for all three providers). **Check Claude Code** before the recording: OK, first token 2.14 s.
- No API key: before the demo, XAI_API_KEY, ANTHROPIC_API_KEY, OPENAI_API_KEY and CLAUDE_CODE_OAUTH_TOKEN were set in no Windows scope (User, Machine, Process; checked by name, no value printed). After the review, all 10 key and endpoint names that the core knows (`SECRET_VARS` and `SUBSCRIPTION_ENV_DENY` in `crates/copilot-core/src/backend/mod.rs`) were checked the same way: none was set. [`start_blender.ps1`](../../scripts/validation/start_blender.ps1) now removes all 10 from the Blender process; the recorded run used the earlier version, which removed the first three. The core also starts each CLI child without the `SUBSCRIPTION_ENV_DENY` names.
- Voice in: Settings > Listen input file was `.blender\demo2\q\ask.wav`. Before each step the question WAV (SAPI voice "Microsoft Zira Desktop") was copied there, played on the speakers, then **Listen** was clicked with real mouse input. The mic was not used: it cannot be driven by a script. whisper.cpp b5907 with base.en (`scripts/fetch_voice.py` into the gitignored `.voice`) transcribed all 16 questions word for word (see the panel in the video).
- Install: `copilot-cli.exe` built on Windows (`cargo build --release -p copilot-cli`), zip from `scripts/package_addon.py` (SHA256 15b8ce5a…). [`demo_setup.py`](../../scripts/validation/demo_setup.py) installed the zip into a fresh gitignored user folder (`.blender\demo2\user`) in a background Blender and set Core path, Listen input file and Speak answers. The real Blender config was not touched.
- Input: all scene changes used real mouse and keyboard input (`scripts/validation/win_gui.ps1`). No script changed the scene.
- Privacy: two parts of the video have a grey box over the Blender file browser, which opened on the Windows user's Documents folder: 15:15–15:53 (Image > Save As: the folder was typed, then Save As Image) and 16:32–17:13 (Ctrl+S: the folder and name were typed, then Save Blender File). The rest of the window stays visible. The title bar, the panel and Settings show no account name, email or user path. The loopback recorded all sound of the PC; no other sound played.
- Final file: [newbie-jewel-v2.blend](newbie-jewel-v2.blend) (9 vertices, 9 faces, blue Base Color, 1280x720 render size). Saved again without UI data (`strip_ui.py`); the one `\Users\<name>\` left was masked with `redact_home.py`; the file was checked to load. Render: [newbie-jewel-v2.png](newbie-jewel-v2.png) (Eevee, 1280x720). End state: [final screenshot](demo-v2/d19-final.png).
- Time to first token (TTFT): the router answers in 0.1 ms, so TTFT does not apply. "Spoken" is the time from the Listen click to the first answer sound in the audio track (transcription + answer + first sentence of TTS).

| # | Time | Question (voice) | Copilot answer (short) | Source | TTFT | Spoken | Followed? | Worked? |
|---|---|---|---|---|---|---|---|---|
| 1 | 00:27 | How do I change the shape of the cube? | Hover the 3D viewport and press Tab. Label **Tab** ([shot](demo-v2/d01.png)) | router | – | 2.1 s | Yes: Tab (00:51) | Yes: Edit Mode |
| 2 | 01:06 | How do I look at it from the front? | Numpad 1; no numpad: click the -Y circle of the axis gizmo | router | – | 1.5 s | Yes: clicked -Y (01:31). The input helper has no numpad keys | Yes: Front Orthographic |
| 3 | 01:48 | How do I cut a ring around the middle? | Loop cut: Ctrl+R, hover a side edge, click, Enter | router | – | 1.6 s | Yes (02:12) | Yes: middle ring |
| 5 | 02:45 | How do I make the middle ring bigger? | Select the middle ring face, press S, **move the mouse inward**, click | router | – | 1.8 s | Partly: S, moved inward (it shrank), then the learner moved outward and clicked (03:42–03:52). The first S at 03:16 went to the sidebar (helper put the mouse there) | Yes, against the answer: "inward" makes it smaller (V3) |
| 7 | 04:10 | How do I pick only the bottom corners? | Alt+Z (X-ray), B and drag a box around the bottom corners | router | – | 1.7 s | Yes (04:39) | No: B adds to the selection, the ring stayed selected (V4) |
| 7b | 05:05 | The middle ring is still selected too. How do I select only the bottom corners? | Alt+A, Alt+Z for X-ray, 1 for vertex mode, B and drag, check 4 corners, Alt+Z off when done ([shot](demo-v2/d07b.png)) | LLM (haiku) | 7.85 s (total 9.65 s) | 9.4 s | Partly: Alt+A, 1, B drag (05:41). Alt+Z skipped: X-ray was on, Alt+Z would turn it off (V4) | Yes: bottom corners only |
| 8 | 06:03 | How do I make it pointy at the bottom? | Guide "Make a point": Alt+A, 3, click the bottom face, M > At Center ([shot](demo-v2/d08.png)) | router (guide) | – | 1.5 s | Yes (06:33–06:50); the guide went from Step 2 to done without Next | Yes: the bottom is a point |
| 10 | 07:14 | How do I move the point down? | G, Z, move down or type -1, Enter | router | – | 1.5 s | Partly: G did nothing (no vertex selected in face mode) and Z opened the shading pie (07:55, V5). The learner used Q7b's "1, click" to select the point (08:16), then G, Z, -1, Enter (08:21). The first try at 07:41 typed no "-1" (helper error) | Yes: point 1 m lower |
| 11 | 08:39 | How do I select the top? | Alt+Z (X-ray), B and drag a box around the top | router | – | 1.5 s | Partly: Alt+A first (from Q7b), Alt+Z skipped (X-ray on), B drag (09:07) | Yes: top only |
| 12 | 09:26 | How do I make the top smaller? | Select the top face, S, move the mouse inward, click | router | – | 1.7 s | Yes (09:53) | Yes |
| 13 | 10:14 | How do I leave edit mode? | Hover the 3D viewport and press Tab | router | – | 1.7 s | Yes: Tab, then Alt+Z (X-ray off, Q7b step 6) (10:40) | Yes: Object Mode |
| 14 | 10:48 | How do I make the faces look flat? | Right-click the object, Shade Flat | router | – | 1.6 s | Yes (11:12) | Yes |
| 15 | 11:29 | How do I give it a color? | Guide "Give it a color": Material tab (Show me), New if none, Base Color | router (guide) | – | 1.4 s | Yes: Show me (11:53), the guide skipped New (the cube has a material), Base Color, Hex 1E6FE8, Done (12:06–12:40) | Yes: blue |
| 16 | 12:52 | How do I take a picture of my gem? | Output tab for the size, F12, Image > Save As to keep it | router | – | 1.5 s | Yes: Output tab 1280x720 (13:21), F12 (13:54) | Yes: render window |
| 17 | 14:25 | How do I save the picture? | F11 shows the render window, Image > Save As (Shift+Alt+S), pick a folder and a name, Save As Image | router | – | 1.6 s | Yes: F11 (15:02), Shift+Alt+S, typed the folder and name (grey part) | Yes: PNG saved |
| 18 | 16:05 | How do I save my work? | Ctrl+S, pick a folder and a name, Save | router | – | 1.6 s | Yes: Ctrl+S, typed the folder and name (grey part); the first Save click only ended the text edit | Yes: .blend saved |

Numbers 4, 6 and 9 of the first demo were rephrasings; this time no rephrasing was needed, so they are left out. Q7b is a follow-up question.

### Compared with the first demo

| | First demo (no key) | Demo v2 (Claude Code subscription) |
|---|---|---|
| Questions | 18 (2 rephrasings) | 16 (15 steps + 1 follow-up, no rephrasing) |
| Router answers | 5 | 15 |
| LLM answers | 0 | 1 (Q7b, haiku, TTFT 7.85 s) |
| No-key messages | 13 | 0 |
| Off-copilot steps | 11 | 0 |
| Partly followed (the answer was wrong or incomplete; the learner used another copilot answer or common sense) | 0 | 4 (Q5, Q7b, Q10, Q11) |
| Voice | none | 16 questions by Listen, all transcribed right; 16 answers spoken |
| Video | 13:20, 1920x770, no sound, 2 grey parts (full frame) | 17:26, 1920x1080, with sound, 2 grey boxes (file browser only) |
| Result | Jewel finished, 9 vertices, 9 faces | Jewel finished, 9 vertices, 9 faces |

The v2 router intents from the first demo's findings (F1–F3, F8) answered every step that needed an LLM or was off-copilot before. The shortfalls are now in the answer content and in the panel. Each one is a finding in [v3-findings.md](v3-findings.md):

1. V1: the session line showed "Dead · 0 turns" after `use_session` and a File > New, before the first ask.
2. V2: LLM answers show raw Markdown (`**Alt+A**`) in the panel.
3. V3: "make the middle ring bigger" says "move the mouse inward".
4. V4: the select-part answers toggle X-ray blindly and keep the old selection.
5. V5: the Move answer after the Make a point guide does not say to select the point.
6. V6: long answers push Send and Listen out of the visible panel.
7. V7: subscription answers show a dollar cost.
8. V8: an LLM answer is first heard 9.4 s after Listen; a voice answer of 6 steps is about 45 s of speech.

## Panel UX check (Windows, 150 %)

Date: 2026-12-06. Branch `feat/panel-ux`. The check covers the reworked panel (icon toolbar, History and Details sub-panels) and the user feedback 1–6 of the same day.

### Setup

1. Built `copilot-cli.exe` (release, `x86_64-pc-windows-gnu`) and the addon zip from this branch.
2. Installed both into the portable Blender 4.5.17 in the gitignored `.blender/` folder, with its own temporary user config. The user's own Blender preferences were not touched.
3. Listen input file: empty (checked in the saved preferences and in shot 13).
4. Resolution: `system.ui_scale` 1.5 (150 %), window maximized at 3440 × 1334, sidebar 420 px wide.
5. LLM: Anthropic (Claude) through the Claude Code subscription (CLI access), model haiku. No API key was set.

### Method

The desktop was in use during the check. So Blender ran with `--enable-event-simulate`: it ignores real input and sends no input to other windows.

- Questions were sent with the ask operator through a file command channel.
- Clicks and hovers were simulated events at positions relative to the sidebar: History, Details, the gear, the tooltips, Stop speech and the Voice drop-down.
- Screenshots came from Blender's own framebuffer (`screen.screenshot`), so windows on top did not show.

### Screenshots

All in [panel-ux/](panel-ux/).

| Shot | State |
|---|---|
| 01-first-start | First start: toolbar, input row, Details closed |
| 02-short-answer | Router answer "how do I extrude?", step view at 1/5 |
| 03a / 03b / 03c | "how do I select a face?" (LLM guide) in the Step, List and Both views |
| 04-guide-step-2 | The same guide after Next, at step 2: the current step is in front, the done step is dim under it |
| 05-d08-guide-and-long-answer | d08: a guide plus the long LLM answer; the input row is still row 2 |
| 06-history-open | History (4) open: the older router answers, same step style |
| 07-details-open | Details open: session drop-down, session line, Memory, totals |
| 08-tooltips | Tooltips of the 11 icon buttons |
| 09-after-stop-speech | The toolbar after Stop speech: the button is gone, Speak answers stays on |
| 10-key-caps-150 / -100 | Alt+A, Ctrl+Shift+Z, Shift+D, Ctrl+B, F12, Esc, Numpad 1 at 150 % and 100 % |
| 11-settings | The Settings popup |
| 12-voice-fallback-details | Details with the note for a voice that is not installed |
| 13-voice-settings / 14-voice-list | The Voice row in Settings and its drop-down |
| 15-wrap-150 / -100 | A long answer with 6 key-cap steps in the Both view at 150 % and 100 %, wrapped with the V9 width: no label is cut |

### Checks

| Check | Result | How |
|---|---|---|
| Every icon button shows its tooltip | Pass | Hovered 11 controls: Listen, Speak answers, Stop speech, Ask here, Clear highlight, New chat, Settings, Send, Next, Stop guide, Steps view (shot 08) |
| The input row stays in view | Pass | The input row is row 2 in every shot, also with a long answer (05) and History open (06) |
| Text to speech can be turned off | Pass | Speak answers off: `speak_id` None, queue dropped. Stop speech clicked: `speak_id` 17 → None, Speak answers still on |
| No dollar value on subscription answers | Pass | LLM meta, Details totals, Settings totals and router meta show no `$` (05, 06, 07, 11) |
| No Markdown marks | Pass | No `**`, `#` or backticks in any answer |
| No addon JSON or code block | Pass | The "how do I select a face?" answer shows only the steps (03a) |
| Key caps do not overlap | Pass | Text caps (Alt, Ctrl, Esc, F12, numpad) get room at 150 % and 100 % (10) |
| Step, List and Both views | Pass | The cycle button goes Step → List → Both → Step; its tooltip names the next view (03a–c, 08) |
| Voice choice | Pass | The drop-down lists System default, then the 23 SAPI voices. Zira spoke Test voice. A gone voice (Hazel) fell back to the default with a note. Clicking System default stored an empty name (12–14) |

### V9 wrap width measure

Measured in the same Blender with `blf` and the UI style (widget font 11 pt):

| Value | Measure | Used |
|---|---|---|
| Px a character of real answer text, at scale 1 | 4.8 to 5.66 | `CHAR_PX = 6.0` (was 7.0) |
| Usable width of an icon label line, 420 px sidebar at 150 % | 289 px, so 87 px at scale 1 go to the category tabs, the box and the icon | `PANEL_MARGIN_PX = 88.0` (was 48.0) |
| Icon or key-cap slot | 20 px at scale 1 (UI_UNIT_X); Alt and Ctrl caps are 2 slots wide | `SLOT_CHARS = 20 / CHAR_PX` for the step prefix |

A 420 px sidebar at 150 % and a 280 px sidebar at 100 % both wrap at 32 characters. The narrowest sidebar was not shot. Blender shows a sidebar at its full width or hides it when the area is too small, and it ignored the simulated drag on the sidebar edge. A narrower sidebar wraps at fewer characters with the same formula.

### Bugs found and fixed

1. `separator_spacer()` in the toolbar broke the sidebar layout: Send was gone and the rows after it were indented. Fix: left and right sub-rows.
2. The Settings popup and the Preferences page showed `$0.0000` in the totals of a subscription session. Fix: they use the same subscription rule as the panel.
3. Router answers showed "· $0". Fix: a router answer shows no cost, because it never costs money.
4. Feedback 5: the A cap of Alt+A drew over the Alt cap. Blender draws a text key cap wider than its icon slot. Fix: a text cap gets room after it.

### Why the two step views differed (feedback 4)

Before this change, the model output chose the view. The panel used the one-step guide only when a reply carried a guide steps block: the LLM for "how do I select a face?" and router recipes like "make it pointy". Other answers with steps showed as a numbered list. Now every answer with 2 or more numbered steps gets the Step, List and Both views. Step is the default, and the choice is kept in the preferences.

### Seen, not changed

- The Details header says "1 turns" for one turn.
- The session turn count stays after New chat, because New chat keeps the session.
