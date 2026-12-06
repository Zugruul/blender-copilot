"""The text-to-speech voice choice (feedback 6): the voice list with System
default first, the fallback when the chosen voice is gone, the test sentence.
No bpy: settings_model is pure."""

import unittest

import _paths  # noqa: F401
from blender_copilot import settings_model as sm


class VoiceItemsTest(unittest.TestCase):
    def test_system_default_comes_first_then_the_backend_voices(self):
        items = sm.voice_items(["Microsoft Zira Desktop", "Microsoft David Desktop"], "")
        self.assertEqual([i[0] for i in items],
                         [sm.VOICE_DEFAULT, "Microsoft Zira Desktop", "Microsoft David Desktop"])
        self.assertEqual(items[0][1], "System default")
        self.assertTrue(all(i[2] for i in items))

    def test_a_chosen_voice_that_is_gone_still_shows_and_says_so(self):
        items = sm.voice_items(["Zira"], "Hazel")
        self.assertEqual([i[0] for i in items], [sm.VOICE_DEFAULT, "Zira", "Hazel"])
        self.assertEqual(items[2][1], "Hazel (not installed)")

    def test_before_the_list_is_known_the_chosen_voice_shows_as_it_is(self):
        items = sm.voice_items([], "Zira")
        self.assertEqual([(i[0], i[1]) for i in items[1:]], [("Zira", "Zira")])


class VoiceFallbackTest(unittest.TestCase):
    def test_no_choice_is_the_system_default_without_a_note(self):
        self.assertEqual(sm.chosen_voice({"tts_voice": ""}, ["Zira"]), (None, None))

    def test_an_installed_voice_is_used(self):
        self.assertEqual(sm.chosen_voice({"tts_voice": "Zira"}, ["Zira"]), ("Zira", None))

    def test_an_unknown_list_keeps_the_choice(self):
        self.assertEqual(sm.chosen_voice({"tts_voice": "Zira"}, []), ("Zira", None))

    def test_a_voice_that_is_gone_falls_back_to_the_default_with_a_note(self):
        voice, note = sm.chosen_voice({"tts_voice": "Hazel"}, ["Zira", "David"])
        self.assertIsNone(voice)
        self.assertEqual(note, "Voice Hazel is not installed: the system default speaks.")

    def test_the_speech_options_use_the_fallback(self):
        settings = dict(sm.DEFAULTS, tts_voice="Hazel", tts_rate=1)
        self.assertEqual(sm.tts_options(settings, ["Zira"]), {"rate": 1})
        self.assertEqual(sm.tts_options(settings, ["Hazel"]), {"rate": 1, "voice": "Hazel"})
        self.assertEqual(sm.tts_options(settings), {"rate": 1, "voice": "Hazel"})

    def test_the_test_sentence_is_short(self):
        self.assertLessEqual(len(sm.TEST_SENTENCE.split()), 12)
        self.assertTrue(sm.TEST_SENTENCE.endswith("."))


if __name__ == "__main__":
    unittest.main()
