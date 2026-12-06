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
