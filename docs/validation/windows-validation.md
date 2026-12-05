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
| 2. "make the cube smoother" had no router intent. With no key it gave the no-key message; with a key it needed a paid LLM call. | No intent for "smooth" / "smoother" / "subdivision surface". | 1681e57 | 2580b81: new `subdivision_surface` intent (any mode) with the Modifier tab highlight. "shade smooth" stays its own intent. |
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
