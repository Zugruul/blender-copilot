"""The Copilot panel model without bpy: Option 06 (icon toolbar) with round 2
option B (closed History and Details sub-panels)."""

import unittest

import _paths  # noqa: F401
from blender_copilot import panel_model as pm
from blender_copilot import settings_model as sm
from blender_copilot.highlight_target import format_usage

D08_ANSWER = (
    "To select only the bottom corners:\n"
    "1. Press **Alt+A** to deselect everything.\n"
    "2. Press the **1** key for vertex select.\n"
    "3. Press `Alt+Z` for X-ray.\n"
    "4. Press B and drag a box around the bottom corners.\n"
    "5. Check the header: it says 4/12 vertices.\n"
    "6. Now press G to move them."
)


def _msg(role, text, meta="", tab=None):
    return {"role": role, "text": text, "meta": meta, "show_me_tab": tab}


def _view(**kw):
    view = {"listen": "idle", "guide": None, "messages": [], "asks": [], "speak": True,
            "speaking": False, "steps_view": "STEP", "local_index": 0}
    view.update(kw)
    return view


def _kinds(rows):
    return [r[0] for r in rows]


def _toolbar(rows):
    return next(r[1] for r in rows if r[0] == "toolbar")


def _nav(buttons):
    """The guide buttons without the spacer and the steps view cycle button."""
    return [b for b in buttons if b["kind"] != "spacer" and b["name"] != "copilot.steps_view_cycle"]


def _texts(rows):
    return [r[1] for r in rows if r[0] in ("line", "text", "head", "meta", "guide")]


GUIDE = {"id": "g1", "title": "Make a point", "step": 2, "total": 3,
         "steps": [{"text": "a"}, {"text": "Press **M**, then At Center."}, {"text": "c"}]}


class CleanTextTest(unittest.TestCase):
    def test_bold_marks_go(self):
        self.assertEqual(pm.clean_text("Press **Alt+A** now"), "Press Alt+A now")

    def test_underscore_bold_marks_go(self):
        self.assertEqual(pm.clean_text("the __3D Viewport__"), "the 3D Viewport")

    def test_backticks_go(self):
        self.assertEqual(pm.clean_text("press `Tab`"), "press Tab")

    def test_a_multiplication_sign_stays(self):
        self.assertEqual(pm.clean_text("scale 2 * 3"), "scale 2 * 3")


class StatusWordTest(unittest.TestCase):
    def test_ready_says_the_turns(self):
        self.assertEqual(pm.status_word({"state": "ready", "turns": 7}), "Ready · 7 turns")

    def test_a_running_ask_says_thinking(self):
        self.assertEqual(pm.status_word({"state": "ready", "turns": 7}, thinking=True),
                         "Thinking…")
        self.assertEqual(pm.status_word({"state": "busy", "turns": 7}), "Thinking…")

    def test_a_dead_or_cold_session_starts_on_the_next_question(self):
        for state in ("dead", "cold"):
            word = pm.status_word({"state": state, "turns": 0})
            self.assertEqual(word, "Starts on the next question")
            self.assertNotIn("Dead", word)

    def test_no_session_yet(self):
        self.assertEqual(pm.status_word(None), "Starts on the next question")


class TooltipTest(unittest.TestCase):
    def test_each_listen_state_has_its_own_text(self):
        texts = {s: pm.listen_description(s) for s in pm.LISTEN_TIPS}
        self.assertEqual(sorted(texts), ["idle", "listening", "starting", "transcribing"])
        self.assertEqual(texts["idle"], "Listen: ask by voice")
        self.assertEqual(texts["listening"], "Stop listening and send")
        self.assertEqual(len(set(texts.values())), 4)

    def test_show_me_names_the_tab(self):
        self.assertEqual(pm.show_me_description("MATERIAL"),
                         "Show me: open the Material tab")


class ToolbarTest(unittest.TestCase):
    def test_toolbar_order_and_icons(self):
        items = _toolbar(pm.rows(_view(), 40))
        names = [i["name"] for i in items if i["kind"] != "spacer"]
        self.assertEqual(names, ["copilot.listen", "speak_answers", "copilot.ask_here",
                                 "copilot.clear_highlight", "copilot.new_chat",
                                 "copilot.settings"])
        icons = {i["name"]: i["icon"] for i in items if i["kind"] != "spacer"}
        self.assertEqual(icons, {"copilot.listen": "REC", "speak_answers": "SPEAKER",
                                 "copilot.ask_here": "QUESTION",
                                 "copilot.clear_highlight": "HIDE_ON",
                                 "copilot.new_chat": "FILE_NEW",
                                 "copilot.settings": "PREFERENCES"})
        # New chat and Settings sit at the right, after a spacer.
        kinds = [i["kind"] for i in items]
        self.assertEqual(kinds.index("spacer"), 4)

    def test_speak_is_a_toggle_in_the_toolbar(self):
        items = _toolbar(pm.rows(_view(), 40))
        speak = next(i for i in items if i["name"] == "speak_answers")
        self.assertEqual(speak["kind"], "prop")
        self.assertTrue(speak["toggle"])

    def test_no_speak_toggle_without_preferences(self):
        items = _toolbar(pm.rows(_view(speak=False), 40))
        self.assertNotIn("speak_answers", [i.get("name") for i in items])

    def test_listen_keeps_its_state_icon_and_alert(self):
        items = _toolbar(pm.rows(_view(listen="listening"), 40))
        listen = items[0]
        self.assertEqual((listen["icon"], listen["alert"]), ("SNAP_FACE", True))
        self.assertEqual(_toolbar(pm.rows(_view(listen="starting"), 40))[0]["icon"], "TIME")

    def test_all_icon_buttons_have_no_text(self):
        for item in _toolbar(pm.rows(_view(), 40)):
            self.assertEqual(item.get("text", ""), "")


class RowsTest(unittest.TestCase):
    def test_the_input_row_follows_the_toolbar(self):
        rows = pm.rows(_view(messages=[_msg("you", "q"), _msg("copilot", D08_ANSWER)],
                             guide=GUIDE), 24)
        self.assertEqual(_kinds(rows)[:2], ["toolbar", "input"])

    def test_listen_line_under_the_toolbar_only_while_not_idle(self):
        rows = pm.rows(_view(listen="listening"), 40)
        self.assertEqual(rows[1], ("line", "Listening… press Stop to send", "REC"))
        self.assertNotIn("line", _kinds(pm.rows(_view(), 40)))

    def test_send_while_idle(self):
        rows = pm.rows(_view(), 40)
        self.assertEqual(next(r for r in rows if r[0] == "input")[1:],
                         ("copilot.ask", "PLAY", False))

    def test_pending_asks_give_stop_and_no_send(self):
        rows = pm.rows(_view(asks=[("thinking", 3.4, 11)]), 40)
        self.assertEqual(next(r for r in rows if r[0] == "input")[1:],
                         ("copilot.stop", "CANCEL", True))

    def test_a_running_ask_gives_the_thinking_line_under_the_input(self):
        rows = pm.rows(_view(asks=[("thinking", 3.4, 11)]), 40)
        i = _kinds(rows).index("input")
        self.assertEqual(rows[i + 1], ("line", "Thinking… 3.4 s (#11)", "TIME"))

    def test_a_queued_ask_gives_the_queue_line(self):
        rows = pm.rows(_view(asks=[("queued", 1, 12)]), 40)
        self.assertIn(("line", sm.queue_line(1), "SORTTIME"), rows)

    def test_guide_strip_says_n_of_total_and_the_step_text(self):
        rows = pm.rows(_view(guide=GUIDE), 40)
        self.assertIn(("guide", "2/3 Make a point"), rows)
        step = next(r[1] for r in rows if r[0] == "step")
        self.assertEqual((step["caps"], step["text"], step["state"]),
                         ([["EVENT_M"]], "At Center.", "current"))

    def test_guide_buttons_middle_step(self):
        buttons = _nav(next(r[1] for r in pm.rows(_view(guide=GUIDE), 40) if r[0] == "buttons"))
        self.assertEqual([(b["name"], b["icon"], b["enabled"]) for b in buttons],
                         [("copilot.guide_back", "TRIA_LEFT", True),
                          ("copilot.guide_next", "TRIA_RIGHT", True),
                          ("copilot.guide_stop", "PANEL_CLOSE", True)])

    def test_guide_buttons_first_and_last_step(self):
        first = dict(GUIDE, step=1)
        last = dict(GUIDE, step=3)
        b1 = _nav(next(r[1] for r in pm.rows(_view(guide=first), 40) if r[0] == "buttons"))
        self.assertFalse(b1[0]["enabled"])
        b3 = _nav(next(r[1] for r in pm.rows(_view(guide=last), 40) if r[0] == "buttons"))
        names = [b["name"] for b in b3]
        self.assertIn("copilot.guide_done", names)
        self.assertNotIn("copilot.guide_next", names)
        done = next(b for b in b3 if b["name"] == "copilot.guide_done")
        self.assertEqual(done["icon"], "CHECKMARK")

    def test_stop_guide_icon_differs_from_stop_answer(self):
        buttons = _nav(next(r[1] for r in pm.rows(_view(guide=GUIDE), 40) if r[0] == "buttons"))
        self.assertNotEqual(buttons[-1]["icon"], "CANCEL")

    def test_the_answer_box_shows_the_newest_question_and_answer_only(self):
        msgs = [_msg("you", "old q"), _msg("copilot", "old a"),
                _msg("you", "how do I select the bottom"),
                _msg("copilot", "Press **B**.", meta="router · 0.1 ms")]
        rows = pm.rows(_view(messages=msgs), 40)
        texts = _texts(rows)
        self.assertIn("You: how do I select the bottom", texts)
        self.assertIn("Press B.", texts)
        self.assertIn("router · 0.1 ms", texts)
        self.assertNotIn("old a", texts)

    def test_the_question_head_is_one_line(self):
        msgs = [_msg("you", "how do I select only the bottom corners of the cube"),
                _msg("copilot", "a")]
        head = next(r for r in pm.rows(_view(messages=msgs), 24) if r[0] == "head")
        self.assertLessEqual(len(head[1]), 24)
        self.assertTrue(head[1].endswith("…"))

    def test_show_me_only_with_a_tab(self):
        msgs = [_msg("you", "q"), _msg("copilot", "a", tab="MATERIAL")]
        head = next(r for r in pm.rows(_view(messages=msgs), 40) if r[0] == "head")
        self.assertEqual(head[2], "MATERIAL")
        msgs[1]["show_me_tab"] = None
        head = next(r for r in pm.rows(_view(messages=msgs), 40) if r[0] == "head")
        self.assertIsNone(head[2])

    def test_an_error_entry_gives_an_error_row(self):
        msgs = [_msg("you", "q"), _msg("error", "No API key")]
        rows = pm.rows(_view(messages=msgs), 40)
        self.assertIn(("text", "No API key", "ERROR"), rows)

    def test_no_message_gives_no_answer_box(self):
        self.assertNotIn("head", _kinds(pm.rows(_view(), 40)))

    def test_a_note_without_a_question_shows_alone(self):
        rows = pm.rows(_view(messages=[_msg("copilot", "Guide done: Make a point")]), 40)
        self.assertNotIn("head", _kinds(rows))
        self.assertIn(("text", "Guide done: Make a point", "LIGHT"), rows)

    def test_d08_rows_keep_the_input_near_the_top_at_150_and_100_percent(self):
        msgs = [_msg("you", "q%d" % i) if i % 2 == 0 else _msg("copilot", D08_ANSWER)
                for i in range(6)]
        for width in (24, 36):  # 150 % and 100 % at the default sidebar width
            rows = pm.rows(_view(messages=msgs, guide=GUIDE), width)
            self.assertEqual(_kinds(rows).index("input"), 1)
            # Only the newest answer is in the main panel.
            self.assertEqual(_kinds(rows).count("head"), 1)


class HistoryTest(unittest.TestCase):
    def test_older_messages_go_to_history(self):
        msgs = [_msg("you", "old q"), _msg("copilot", "old **a**", meta="m"),
                _msg("error", "boom"), _msg("you", "new q"), _msg("copilot", "new a")]
        older = pm.older_messages(msgs)
        self.assertEqual([m["text"] for m in older], ["old q", "old **a**", "boom"])
        rows = pm.history_rows(older, 40)
        self.assertIn(("text", "old q", "USER"), rows)
        self.assertIn(("text", "old a", "LIGHT"), rows)
        self.assertIn(("text", "boom", "ERROR"), rows)
        self.assertIn(("meta", "m"), rows)

    def test_no_question_means_no_history_but_older_notes(self):
        self.assertEqual(pm.older_messages([]), [])
        msgs = [_msg("copilot", "a"), _msg("copilot", "b")]
        self.assertEqual([m["text"] for m in pm.older_messages(msgs)], ["a"])

    def test_history_header(self):
        self.assertEqual(pm.history_label(3), "History (3)")


class DetailsTest(unittest.TestCase):
    INFO = {"session": "s1", "label": "Claude Code · haiku", "state": "ready", "turns": 7,
            "backend": {"provider": "anthropic", "access": "cli"}}
    TOTALS = [{"provider": "anthropic", "access": "cli", "answers": 2, "cost_usd": 0.0024,
               "latency_ms": 2000.0}]
    API = [{"provider": "anthropic", "access": "api", "answers": 2, "cost_usd": 0.0024,
            "latency_ms": 2000.0}]

    def test_details_hold_the_session_line_memory_and_totals(self):
        lines = pm.details_lines(self.INFO, 70, {"turns": 3, "tokens": 900, "budget": 6000},
                                 self.TOTALS)
        self.assertEqual(lines[0], sm.session_line(self.INFO, 70))
        self.assertIn("Memory: 3 turns · 900/6000 tokens", lines)
        self.assertTrue(any(line.startswith("Session: ") for line in lines))

    def test_a_subscription_total_has_no_dollar(self):
        lines = pm.details_lines(self.INFO, None, None, self.TOTALS)
        self.assertFalse([line for line in lines if "$" in line], lines)

    def test_an_api_total_keeps_the_dollar_also_when_a_subscription_session_shows(self):
        lines = pm.details_lines(self.INFO, None, None, self.API)
        self.assertTrue([line for line in lines if "$" in line], lines)

    def test_totals_line_drops_the_dollar_per_item_by_its_access(self):
        # Review 1 finding 1: 3 Anthropic CLI answers and 2 OpenAI API answers.
        mixed = [{"provider": "anthropic", "access": "cli", "answers": 3, "cost_usd": 0.0,
                  "latency_ms": 3000.0},
                 {"provider": "openai", "access": "api", "answers": 2, "cost_usd": 0.0123,
                  "latency_ms": 2000.0}]
        self.assertEqual(sm.totals_line(mixed),
                         "Session: Anthropic (Claude) subscription 3 answers, 1000 ms each; "
                         "OpenAI 2 answers, $0.0123, 1000 ms each")
        line = sm.totals_line(self.TOTALS)
        self.assertNotIn("$", line)
        self.assertIn("2 answers", line)
        self.assertIn("$0.0024", sm.totals_line(self.API))


class UsageTest(unittest.TestCase):
    def test_a_cli_answer_has_no_dollar(self):
        reply = {"source": "llm", "usage": {"latency_ms": 9650.0, "model": "haiku",
                                            "cost_usd": 0.0012, "input_tokens": 1899,
                                            "output_tokens": 1973, "access": "cli",
                                            "cost_kind": "notional"}}
        line = format_usage(reply)
        self.assertNotIn("$", line)
        self.assertIn("1899 in / 1973 out", line)

    def test_an_api_answer_keeps_the_dollar(self):
        reply = {"source": "llm", "usage": {"latency_ms": 10.0, "model": "x",
                                            "cost_usd": 0.0012, "access": "api"}}
        self.assertIn("$0.0012", format_usage(reply))


if __name__ == "__main__":
    unittest.main()
