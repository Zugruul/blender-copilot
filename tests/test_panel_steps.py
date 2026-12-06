"""Answers and guide steps as compact step rows: key caps, a kind icon per
command, the addon JSON block never shown, Stop speech."""

import unittest

import _paths  # noqa: F401
from blender_copilot import panel_model as pm

# The answer of the user's screenshot (2026-12-06), as it streamed in.
FACE_TEXT = (
    "1. Hover your mouse over the **3D Viewport**, the big editor showing your Cube.\n"
    "2. Press **3** on the main keyboard (not the numpad) to switch to **Face select mode**. "
    "You can also click the face-shaped icon in the viewport's **header** at the top.\n"
    "3. Click any side of the cube. That face turns orange.\n"
    "4. To select more faces, hold **Shift** and click them. To clear your selection, "
    "press **Alt+A**."
)
FACE_JSON = (
    '{"steps": {"highlight": {"kind":"region","area_type":"VIEW_3D","region_type":"HEADER",'
    '"keys":["3"]}, "steps": [{"text": "Hover over the 3D Viewport and press 3 to switch to '
    'Face select mode.", "highlight": {"kind":"region","area_type":"VIEW_3D","region_type":'
    '"HEADER","keys":["3"]}, "done_when": {"select_mode":["FACE"]}}, {"text": "Click one side '
    'of the cube to select a face.", "highlight": {"kind":"viewport_point","keys":[]}, '
    '"done_when": {"selected_faces":{"min":1,"max":1}}}]}}'
)


def _msg(role, text, meta="", tab=None):
    return {"role": role, "text": text, "meta": meta, "show_me_tab": tab}


def _view(**kw):
    view = {"listen": "idle", "guide": None, "messages": [], "asks": [], "speak": True,
            "speaking": False, "steps_view": "STEP", "local_index": 0}
    view.update(kw)
    return view


def _steps(rows):
    return [r[1] for r in rows if r[0] == "step"]


def _all_text(rows):
    out = []
    for r in rows:
        if r[0] == "step":
            out.append(r[1]["text"])
        elif r[0] in ("text", "head", "meta", "guide", "line"):
            out.append(r[1])
    return "\n".join(out)


class AddonBlockTest(unittest.TestCase):
    def test_the_screenshot_answer_shows_no_json_and_no_markdown(self):
        for tail in ("\n\n```json\n" + FACE_JSON + "\n```", "\n```json\n" + FACE_JSON[:40],
                     "\n" + FACE_JSON, "\n```json"):
            msgs = [_msg("you", "how do I select a face?"), _msg("copilot", FACE_TEXT + tail)]
            shown = _all_text(pm.rows(_view(messages=msgs, steps_view="LIST"), 40))
            for bad in ("```", "{", '"steps"', "highlight", "**"):
                self.assertNotIn(bad, shown, tail)
            self.assertIn("orange", shown)

    def test_strip_addon_block_keeps_other_code(self):
        self.assertEqual(pm.strip_addon_block(FACE_TEXT + "\n```json\n" + FACE_JSON + "\n```"),
                         FACE_TEXT)
        self.assertEqual(pm.strip_addon_block('Press E.\n{"highlight": {"kind": "none"}}'),
                         "Press E.")
        code = "Type:\n```\nprint(1)\n```"
        self.assertEqual(pm.strip_addon_block(code), code)

    def test_speech_never_gets_the_block(self):
        self.assertEqual(pm.speakable("Press E.\n```json\n{\"highl"), "Press E.")


class KeyCapTest(unittest.TestCase):
    def test_combos_and_single_keys_become_caps(self):
        self.assertEqual(pm.key_caps("Press Alt+A to deselect."), [["EVENT_ALT", "EVENT_A"]])
        self.assertEqual(pm.key_caps("Press Ctrl+Shift+Z to redo."),
                         [["EVENT_CTRL", "EVENT_SHIFT", "EVENT_Z"]])
        self.assertEqual(pm.key_caps("Press 3 for face select."), [["EVENT_THREEKEY"]])
        self.assertEqual(pm.key_caps("Press Tab, then press E."), [["EVENT_TAB"], ["EVENT_E"]])
        self.assertEqual(pm.key_caps("Press Numpad 1."), [["EVENT_PAD1"]])
        self.assertEqual(pm.key_caps("Press F12 to render."), [["EVENT_F12"]])
        self.assertEqual(pm.key_caps("Press G, then Z."), [["EVENT_G"], ["EVENT_Z"]])
        self.assertEqual(pm.key_caps("Hold Shift and click them."), [["EVENT_SHIFT"]])
        self.assertEqual(pm.key_caps("Click Save."), [])

    def test_shift_click_is_a_key_and_a_mouse_action(self):
        step = pm.step_view("Shift+click to add more faces.")
        self.assertEqual(step["caps"], [["EVENT_SHIFT"]])
        self.assertEqual(step["kind"], "MOUSE_LMB")


class StepKindTest(unittest.TestCase):
    def kind(self, text, highlight=None):
        return pm.step_view(text, highlight)["kind"]

    def test_each_kind_of_command_has_its_icon(self):
        self.assertEqual(self.kind("Click any side of the cube."), "MOUSE_LMB")
        self.assertEqual(self.kind("Drag a box around the corners."), "MOUSE_LMB_DRAG")
        self.assertEqual(self.kind("Right-click the object."), "MOUSE_RMB")
        self.assertEqual(self.kind("Scroll for more segments."), "MOUSE_MMB_SCROLL")
        self.assertEqual(self.kind("Hover the 3D viewport."), "MOUSE_MOVE")
        self.assertEqual(self.kind("Pick Object > Apply > Scale."), "COLLAPSEMENU")
        self.assertEqual(self.kind("Press Tab to enter Edit Mode."), "EDITMODE_HLT")
        self.assertEqual(self.kind("Press 3 to switch to Face select mode."), "FACESEL")
        self.assertEqual(self.kind("Press 1 for vertex select."), "VERTEXSEL")
        self.assertEqual(self.kind("Go back to Object Mode."), "OBJECT_DATAMODE")
        self.assertIsNone(self.kind("Press E."))

    def test_a_guide_highlight_gives_the_region_or_point_icon(self):
        region = {"kind": "region", "area_type": "VIEW_3D", "region_type": "HEADER"}
        self.assertEqual(self.kind("Look at the header.", region), "RESTRICT_SELECT_OFF")
        self.assertEqual(self.kind("Look here.", {"kind": "viewport_point"}), "PIVOT_CURSOR")
        self.assertEqual(self.kind("Open it.", {"kind": "properties_tab", "tab": "MATERIAL"}),
                         "PROPERTIES")

    def test_a_press_step_shows_the_caps_and_the_rest_only(self):
        step = pm.step_view("Press **Alt+A** to deselect everything.")
        self.assertEqual(step["caps"], [["EVENT_ALT", "EVENT_A"]])
        self.assertEqual(step["text"], "Deselect everything.")
        self.assertEqual(pm.step_view("Press E.")["text"], "")


class AnswerStepsTest(unittest.TestCase):
    def test_a_numbered_answer_gives_numbered_step_rows(self):
        msgs = [_msg("you", "how do I select a face?"), _msg("copilot", FACE_TEXT)]
        steps = _steps(pm.rows(_view(messages=msgs, steps_view="LIST"), 40))
        self.assertEqual([s["n"] for s in steps], [1, 2, 3, 4])
        self.assertEqual(steps[1]["caps"], [["EVENT_THREEKEY"]])
        self.assertEqual(steps[1]["kind"], "FACESEL")
        self.assertEqual(steps[2]["kind"], "MOUSE_LMB")
        self.assertEqual(steps[3]["caps"], [["EVENT_SHIFT"], ["EVENT_ALT", "EVENT_A"]])

    def test_a_router_answer_keeps_its_head_line(self):
        text = "Extrude:\n1. Select faces or edges.\n2. Press E.\n3. Click to confirm."
        rows = pm.rows(_view(messages=[_msg("you", "q"), _msg("copilot", text)],
                             steps_view="LIST"), 40)
        self.assertIn(("text", "Extrude:", "LIGHT"), rows)
        self.assertEqual([s["n"] for s in _steps(rows)], [1, 2, 3])

    def test_a_long_step_wraps_under_its_row(self):
        text = "1. " + "Move the mouse slowly across the whole viewport " * 3
        rows = pm.rows(_view(messages=[_msg("you", "q"), _msg("copilot", text)],
                             steps_view="LIST"), 30)
        i = next(k for k, r in enumerate(rows) if r[0] == "step")
        self.assertEqual(rows[i + 1][0], "text")
        self.assertEqual(rows[i + 1][2], "BLANK1")


GUIDE = {"id": "g1", "title": "Make a point", "step": 2, "total": 3,
         "steps": [{"text": "Press Tab for Edit Mode."},
                   {"text": "Press Alt+A, then 3, click the bottom face.",
                    "highlight": {"kind": "viewport_point"}},
                   {"text": "Press M and pick At Center."}]}


class GuideStepsTest(unittest.TestCase):
    def test_the_current_step_comes_first_and_stands_out(self):
        rows = pm.rows(_view(guide=GUIDE), 40)
        g = next(k for k, r in enumerate(rows) if r[0] == "guide")
        self.assertEqual(rows[g + 1][0], "step")
        current = rows[g + 1][1]
        self.assertEqual((current["n"], current["state"]), (2, "current"))
        self.assertEqual(current["caps"], [["EVENT_ALT", "EVENT_A"], ["EVENT_THREEKEY"]])

    def test_done_steps_shrink_to_one_dim_line_after_the_buttons(self):
        rows = pm.rows(_view(guide=GUIDE), 40)
        kinds = [r[0] for r in rows]
        done = [r[1] for r in rows if r[0] == "step" and r[1]["state"] == "done"]
        self.assertEqual([d["n"] for d in done], [1])
        self.assertEqual(done[0]["kind"], "CHECKMARK")
        b = kinds.index("buttons")
        d = next(k for k, r in enumerate(rows) if r[0] == "step" and r[1]["state"] == "done")
        self.assertGreater(d, b)
        self.assertTrue(d + 1 == len(rows) or rows[d + 1][2:3] != ("BLANK1",))

    def test_later_steps_are_not_shown(self):
        rows = pm.rows(_view(guide=GUIDE), 40)
        self.assertNotIn("At Center", _all_text(rows))


class StopSpeechTest(unittest.TestCase):
    def test_stop_speech_shows_next_to_speak_while_speaking(self):
        items = next(r[1] for r in pm.rows(_view(speaking=True), 40) if r[0] == "toolbar")
        names = [i.get("name") for i in items]
        self.assertEqual(names.index("copilot.stop_speech"), names.index("speak_answers") + 1)
        stop = items[names.index("copilot.stop_speech")]
        self.assertEqual(stop["icon"], pm.STOP_SPEECH_ICON)
        items = next(r[1] for r in pm.rows(_view(), 40) if r[0] == "toolbar")
        self.assertNotIn("copilot.stop_speech", [i.get("name") for i in items])


if __name__ == "__main__":
    unittest.main()


class GuideAnswerFoldTest(unittest.TestCase):
    TEXT = "1. Hover over the 3D Viewport.\n2. Press Tab to enter Edit Mode.\n3. Press 3."

    def test_the_answer_of_the_running_guide_shows_no_steps_in_the_answer_box(self):
        guide = dict(GUIDE, id="g7")
        entry = dict(_msg("copilot", self.TEXT, meta="LLM haiku · 6.5 s"), guide="g7")
        rows = pm.rows(_view(guide=guide, messages=[_msg("you", "q"), entry]), 40)
        answer = rows[[r[0] for r in rows].index("head"):]
        self.assertFalse([r for r in answer if r[0] == "step"], answer)
        self.assertIn(("meta", "LLM haiku · 6.5 s"), answer)

    def test_an_answer_of_another_guide_keeps_its_list(self):
        entry = dict(_msg("copilot", self.TEXT), guide="g7")
        rows = pm.rows(_view(guide=dict(GUIDE, id="g8"), messages=[_msg("you", "q"), entry]), 40)
        self.assertEqual(len([s for s in _steps(rows) if s["state"] == "plain"]), 3)


def _box(rows):
    """The steps box rows: from its header to its buttons row."""
    kinds = [r[0] for r in rows]
    start = kinds.index("guide")
    end = kinds.index("buttons", start)
    return rows[start:end + 1]


def _buttons(rows):
    return next(r[1] for r in rows if r[0] == "buttons")


class StepsViewTest(unittest.TestCase):
    """Feedback 4: every answer with steps has a step view and an all steps
    view, and a toggle between them."""

    def setUp(self):
        self.msgs = [_msg("you", "how do I select a face?"), _msg("copilot", FACE_TEXT)]

    def test_a_numbered_answer_without_a_guide_gets_the_step_view(self):
        rows = pm.rows(_view(messages=self.msgs), 40)
        box = _box(rows)
        self.assertEqual(box[0], ("guide", "1/4 how do I select a face?"))
        steps = [r[1] for r in box if r[0] == "step"]
        self.assertEqual([(s["n"], s["state"]) for s in steps], [(1, "current")])
        names = {b["name"]: b for b in _buttons(rows) if b["kind"] != "spacer"}
        self.assertFalse(names["copilot.step_move"]["enabled"])  # Back on step 1
        self.assertTrue(names["copilot.step_next"]["enabled"])
        # The answer box keeps only the head and the meta: no steps twice.
        answer = rows[[r[0] for r in rows].index("head"):]
        self.assertFalse([r for r in answer if r[0] == "step"], answer)

    def test_the_local_step_moves_and_done_steps_shrink(self):
        rows = pm.rows(_view(messages=self.msgs, local_index=2), 40)
        self.assertEqual(rows[[r[0] for r in rows].index("guide")][1],
                         "3/4 how do I select a face?")
        steps = _steps(rows)
        self.assertEqual([(s["n"], s["state"]) for s in steps],
                         [(3, "current"), (1, "done"), (2, "done")])

    def test_the_last_local_step_has_no_next(self):
        rows = pm.rows(_view(messages=self.msgs, local_index=9), 40)
        names = {b["name"]: b for b in _buttons(rows) if b["kind"] != "spacer"}
        self.assertFalse(names["copilot.step_next"]["enabled"])
        self.assertEqual(rows[[r[0] for r in rows].index("guide")][1],
                         "4/4 how do I select a face?")

    def test_the_all_steps_view_lists_every_step_and_marks_the_current(self):
        rows = pm.rows(_view(messages=self.msgs, local_index=1, steps_view="LIST"), 40)
        steps = [r[1] for r in _box(rows) if r[0] == "step"]
        self.assertEqual([(s["n"], s["state"]) for s in steps],
                         [(1, "done"), (2, "marked"), (3, "plain"), (4, "plain")])
        self.assertEqual(steps[1]["caps"], [["EVENT_THREEKEY"]])

    def test_the_all_steps_view_of_a_guide_marks_its_current_step(self):
        rows = pm.rows(_view(guide=GUIDE, steps_view="LIST"), 40)
        steps = [r[1] for r in _box(rows) if r[0] == "step"]
        self.assertEqual([(s["n"], s["state"]) for s in steps],
                         [(1, "done"), (2, "marked"), (3, "plain")])
        names = [b.get("name") for b in _buttons(rows)]
        self.assertIn("copilot.guide_next", names)

    def test_both_shows_the_step_card_then_the_full_list(self):
        rows = pm.rows(_view(messages=self.msgs, local_index=1, steps_view="BOTH"), 40)
        steps = [(r[1]["n"], r[1]["state"]) for r in rows if r[0] == "step"]
        self.assertEqual(steps, [(2, "current"), (1, "done"), (2, "marked"), (3, "plain"),
                                 (4, "plain")])
        kinds = [r[0] for r in rows]
        self.assertLess(kinds.index("buttons"), kinds.index("head"))

    def test_the_cycle_button_sits_in_the_buttons_row(self):
        for mode, icon in (("STEP", "FORWARD"), ("LIST", "LINENUMBERS_ON"),
                           ("BOTH", "LONGDISPLAY")):
            for view in (_view(messages=self.msgs, steps_view=mode),
                         _view(guide=GUIDE, steps_view=mode)):
                items = _buttons(pm.rows(view, 40))
                cycle = items[-1]
                self.assertEqual((cycle["name"], cycle["icon"]),
                                 ("copilot.steps_view_cycle", icon))
                self.assertIn("spacer", [i["kind"] for i in items])

    def test_the_cycle_goes_step_list_both_and_the_tooltip_names_the_next(self):
        self.assertEqual(pm.next_steps_view("STEP"), "LIST")
        self.assertEqual(pm.next_steps_view("LIST"), "BOTH")
        self.assertEqual(pm.next_steps_view("BOTH"), "STEP")
        self.assertEqual(pm.next_steps_view("bogus"), "LIST")
        self.assertEqual(pm.steps_view_description("STEP"),
                         "Steps: show all steps as a list")
        self.assertEqual(pm.steps_view_description("LIST"),
                         "Steps: show the step card and the list")
        self.assertEqual(pm.steps_view_description("BOTH"),
                         "Steps: show one step at a time")

    def test_an_answer_without_numbered_steps_has_no_steps_box(self):
        msgs = [_msg("you", "q"), _msg("copilot", "Press E.")]
        self.assertNotIn("guide", [r[0] for r in pm.rows(_view(messages=msgs), 40)])

    def test_steps_entry_is_the_newest_answer_with_steps(self):
        self.assertIs(pm.steps_entry(self.msgs), self.msgs[1])
        self.assertIsNone(pm.steps_entry([_msg("you", "q"), _msg("copilot", "Press E.")]))
        self.assertEqual(pm.step_count(self.msgs), 4)


if __name__ == "__main__":
    unittest.main()


class WideCapTest(unittest.TestCase):
    def test_text_key_caps_are_wide(self):
        for icon in ("EVENT_ALT", "EVENT_CTRL", "EVENT_ESC", "EVENT_DEL", "EVENT_SPACEKEY",
                     "EVENT_F12", "EVENT_PAD1", "EVENT_HOME"):
            self.assertEqual(pm.cap_width(icon), 2, icon)
        for icon in ("EVENT_A", "EVENT_THREEKEY", "EVENT_SHIFT", "EVENT_TAB"):
            self.assertEqual(pm.cap_width(icon), 1, icon)


class StripBlockClassTest(unittest.TestCase):
    """Review 1 finding 2, same class in the addon: a JSON value without an
    addon key is not the addon block."""

    def test_a_fenced_number_list_stays_when_steps_is_named_later(self):
        text = 'The counts:\n```\n[1, 2, 3]\n```\nThe "steps" are above.'
        self.assertEqual(pm.strip_addon_block(text), text)

    def test_json_inside_a_fence_not_for_the_addon_stays(self):
        text = 'Type this:\n```\n{"a": 1}\n```\nThen press Enter.'
        self.assertEqual(pm.strip_addon_block(text), text)

    def test_a_bracket_number_line_stays(self):
        text = 'Do this:\n[1] Select the cube.\n2. Press Tab.'
        self.assertEqual(pm.strip_addon_block(text), text)

    def test_an_addon_fence_is_still_cut_also_when_it_is_still_open(self):
        self.assertEqual(pm.strip_addon_block('1. Press E.\n```json\n{"highlight": {'), "1. Press E.")
        self.assertEqual(pm.strip_addon_block('1. Press E.\n```json'), "1. Press E.")
        self.assertEqual(pm.strip_addon_block('1. Press E.\n```\n{"steps": []}\n```'),
                         "1. Press E.")


class AmountIsNoKeyTest(unittest.TestCase):
    """Review 1 finding 3: a number that is an amount is no key cap."""

    def test_or_with_an_amount_gives_no_cap(self):
        self.assertEqual(pm.key_caps("Press G, move 1 or 2 units"), [["EVENT_G"]])
        self.assertEqual(pm.key_caps("Press G, then move it 1 or 2"), [["EVENT_G"]])

    def test_an_amount_after_then_or_press_gives_no_cap(self):
        self.assertEqual(pm.key_caps("Press R, then 2 times"), [["EVENT_R"]])
        self.assertEqual(pm.key_caps("Hold 2 seconds, then press E"), [["EVENT_E"]])
        self.assertEqual(pm.key_caps("Press S, then 2 %"), [["EVENT_S"]])

    def test_digit_keys_still_work(self):
        self.assertEqual(pm.key_caps("Press 1 or 2 for the select mode"),
                         [["EVENT_ONEKEY"], ["EVENT_TWOKEY"]])
        self.assertEqual(pm.key_caps("Press Alt+A, then 3"),
                         [["EVENT_ALT", "EVENT_A"], ["EVENT_THREEKEY"]])
        self.assertEqual(pm.key_caps("Press G, then X"), [["EVENT_G"], ["EVENT_X"]])


class StepPrefixTest(unittest.TestCase):
    """Review 1 finding 7: an icon or key-cap slot is 20 px at scale 1, which
    is 20 / 6.0 characters of the measured text width."""

    def test_the_prefix_counts_icon_slots_in_characters(self):
        view = {"kind": "EDITMODE_HLT", "caps": [["EVENT_ALT", "EVENT_A"]], "text": "x"}
        # "1. " is 3 characters; kind 1 slot, Alt 2 slots, A 1 slot: 4 slots.
        self.assertEqual(pm.step_prefix(1, view), 3 + 14)
        self.assertEqual(pm.step_prefix(None, {"kind": None, "caps": [], "text": "x"}), 0)


class KeyListTest(unittest.TestCase):
    """Review 2 finding 1: a key list with commas keeps every cap and leaves
    no key in the text."""

    def test_a_digit_list_with_or(self):
        view = pm.step_view("Press 1, 2 or 3 for vertex, edge or face select")
        self.assertEqual(view["caps"], [["EVENT_ONEKEY"], ["EVENT_TWOKEY"], ["EVENT_THREEKEY"]])
        self.assertEqual(view["text"], "For vertex, edge or face select")

    def test_a_letter_list_with_or(self):
        view = pm.step_view("Press X, Y or Z to lock an axis")
        self.assertEqual(view["caps"], [["EVENT_X"], ["EVENT_Y"], ["EVENT_Z"]])
        self.assertEqual(view["text"], "Lock an axis")

    def test_a_list_with_a_comma_before_or_and_with_and(self):
        self.assertEqual(pm.key_caps("Press X, Y, or Z"), [["EVENT_X"], ["EVENT_Y"], ["EVENT_Z"]])
        self.assertEqual(pm.key_caps("Press 1, 2 and 3 in turn"),
                         [["EVENT_ONEKEY"], ["EVENT_TWOKEY"], ["EVENT_THREEKEY"]])

    def test_amounts_and_mixed_words_are_no_list(self):
        self.assertEqual(pm.key_caps("Press G, move 1 or 2 units"), [["EVENT_G"]])
        self.assertEqual(pm.key_caps("Press S, 2 or 3 times"), [["EVENT_S"]])
        self.assertEqual(pm.key_caps("Press G, X and drag"), [["EVENT_G"]])
