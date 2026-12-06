"""The Settings data (providers, models, voice options) without Blender."""

import os
import re
import unittest

import _paths  # noqa: F401

from blender_copilot import settings_model as sm

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


class SettingsModelTest(unittest.TestCase):
    def test_providers_and_models_match_the_core(self):
        with open(os.path.join(ROOT, "crates", "copilot-core", "src", "provider", "mod.rs"),
                  encoding="utf-8") as f:
            source = f.read()
        names = {"xai": "Xai", "anthropic": "Anthropic", "openai": "OpenAi"}
        self.assertEqual([p[0] for p in sm.PROVIDERS], ["xai", "anthropic", "openai"])
        for provider, variant in names.items():
            match = re.search(r"ProviderId::" + variant + r" => &\[([^\]]*)\]", source)
            self.assertIsNotNone(match, variant)
            models = tuple(re.findall(r'"([^"]+)"', match.group(1)))
            self.assertEqual(sm.MODELS[provider], models)
        self.assertEqual(dict((p[0], p[2]) for p in sm.PROVIDERS),
                         {"xai": "XAI_API_KEY", "anthropic": "ANTHROPIC_API_KEY",
                          "openai": "OPENAI_API_KEY"})

    def test_no_setting_holds_a_key(self):
        for name in sm.DEFAULTS:
            self.assertNotIn("key", name.lower(), name)
            self.assertNotIn("token", name.lower(), name)

    def test_llm_field_uses_the_model_of_the_chosen_provider(self):
        s = dict(sm.DEFAULTS, provider="anthropic", model_anthropic="claude-opus-5-5")
        self.assertEqual(sm.llm_field(s), {"provider": "anthropic", "model": "claude-opus-5-5",
                                           "access": "auto"})
        self.assertEqual(sm.llm_field(sm.DEFAULTS), {"provider": "xai", "model": "grok-4.3",
                                                     "access": "api"})
        bad = dict(sm.DEFAULTS, provider="nope", model_xai="gone")
        self.assertEqual(sm.llm_field(bad), {"provider": "xai", "model": "grok-4.3",
                                             "access": "api"})

    def test_voice_options_leave_out_empty_values(self):
        self.assertEqual(sm.stt_options(sm.DEFAULTS),
                         {"model": "base.en", "language": "en", "max_seconds": 30})
        s = dict(sm.DEFAULTS, mic_device=" Headset ", ffmpeg_path="C:\\ff\\ffmpeg.exe",
                 whisper_path="", stt_model="tiny.en", max_seconds=99)
        self.assertEqual(sm.stt_options(s),
                         {"model": "tiny.en", "language": "en", "max_seconds": 60,
                          "device": "Headset", "ffmpeg": "C:\\ff\\ffmpeg.exe"})
        self.assertEqual(sm.tts_options(sm.DEFAULTS), {"rate": 0})
        self.assertEqual(sm.tts_options(dict(sm.DEFAULTS, tts_voice="Zira", tts_rate=-4)),
                         {"rate": -4, "voice": "Zira"})

    def test_key_lines_show_set_or_not_set_never_a_value(self):
        self.assertEqual([t for t, _ in sm.key_lines(None)],
                         ["xAI (Grok): checking…", "Anthropic (Claude): checking…",
                          "OpenAI: checking…"])
        status = {"providers": [
            {"id": "xai", "label": "xAI (Grok)", "env_var": "XAI_API_KEY", "key": True},
            {"id": "anthropic", "label": "Anthropic (Claude)", "env_var": "ANTHROPIC_API_KEY",
             "key": False},
            # A wrong core that sends a value must not show it.
            {"id": "openai", "label": "OpenAI", "env_var": "OPENAI_API_KEY",
             "key": "sk-secret-value"},
        ]}
        lines = sm.key_lines(status)
        self.assertEqual(lines[0], ("xAI (Grok): key set", True))
        self.assertEqual(lines[1], ("Anthropic (Claude): key not set (ANTHROPIC_API_KEY)", False))
        self.assertEqual(lines[2], ("OpenAI: key not set (OPENAI_API_KEY)", False))
        self.assertNotIn("sk-secret", repr(lines))

    def test_setx_help_names_the_variable_and_a_restart(self):
        text = sm.setx_help("OPENAI_API_KEY")
        self.assertIn('setx OPENAI_API_KEY "<your key>"', text)
        self.assertIn("restart Blender", text)

    def test_totals_line(self):
        self.assertEqual(sm.totals_line(None), "")
        self.assertEqual(sm.totals_line([]), "")
        line = sm.totals_line([
            {"provider": "xai", "answers": 2, "cost_usd": 0.0012, "latency_ms": 1800.0},
            {"provider": "openai", "answers": 0, "cost_usd": 0.0, "latency_ms": 0.0},
        ])
        self.assertEqual(line, "Session: xAI (Grok) 2 answers, $0.0012, 900 ms each")

    def test_engine_lines(self):
        self.assertEqual(sm.engine_line("Voice input", {"ready": True, "engine": "whisper.cpp"}),
                         ("Voice input: ready (whisper.cpp)", True))
        self.assertEqual(sm.engine_line("Voice input", {"ready": False, "engine": "whisper.cpp",
                                                        "problem": "ffmpeg was not found."}),
                         ("Voice input: ffmpeg was not found.", False))
        self.assertEqual(sm.engine_line("Voice output", None), ("Voice output: checking…", False))


if __name__ == "__main__":
    unittest.main()
