"""The Settings data without bpy: providers, models, voice options and the
status lines of the Settings popup.

API keys never pass through the addon. The core reads them from environment
variables and reports only whether each one is set.
"""

# (id, label, key environment variable), in the core's order.
PROVIDERS = (
    ("xai", "xAI (Grok)", "XAI_API_KEY"),
    ("anthropic", "Anthropic (Claude)", "ANTHROPIC_API_KEY"),
    ("openai", "OpenAI", "OPENAI_API_KEY"),
)

# The models of each provider; the first one is the default. Same lists as
# ProviderId::models in crates/copilot-core/src/provider/mod.rs.
MODELS = {
    "xai": ("grok-4.3", "grok-4.7"),
    "anthropic": ("claude-haiku-5-5", "claude-sonnet-5-5", "claude-opus-5-5"),
    "openai": ("gpt-6-luna", "gpt-6.1-terra", "gpt-6.2-sol"),
}

STT_MODELS = (
    ("tiny.en", "tiny.en (fast, 78 MB)"),
    ("base.en", "base.en (default, 148 MB)"),
    ("small.en", "small.en (better, 488 MB)"),
)

MAX_SECONDS = 60
CHECKING = "checking…"

DEFAULTS = {
    "provider": "xai",
    "model_xai": MODELS["xai"][0],
    "model_anthropic": MODELS["anthropic"][0],
    "model_openai": MODELS["openai"][0],
    "stt_model": "base.en",
    "mic_device": "",
    "stt_language": "en",
    "max_seconds": 30,
    "ffmpeg_path": "",
    "whisper_path": "",
    "speak_answers": False,
    "tts_voice": "",
    "tts_rate": 0,
}

LABELS = {p[0]: p[1] for p in PROVIDERS}


def llm_field(settings):
    """The "llm" field of an ask: the chosen provider and its model."""
    provider = settings.get("provider")
    if provider not in MODELS:
        provider = DEFAULTS["provider"]
    model = settings.get("model_" + provider)
    if model not in MODELS[provider]:
        model = MODELS[provider][0]
    return {"provider": provider, "model": model}


def _text(settings, name):
    return str(settings.get(name) or "").strip()


def stt_options(settings):
    """The "stt" field of status, listen_start and transcribe; empty values
    are left out, so the core uses its defaults."""
    out = {
        "model": _text(settings, "stt_model") or DEFAULTS["stt_model"],
        "language": _text(settings, "stt_language") or "en",
        "max_seconds": max(1, min(int(settings.get("max_seconds") or 30), MAX_SECONDS)),
    }
    for key, name in (("device", "mic_device"), ("ffmpeg", "ffmpeg_path"),
                      ("whisper", "whisper_path")):
        value = _text(settings, name)
        if value:
            out[key] = value
    return out


def tts_options(settings):
    """The "tts" field of speak and voices."""
    out = {"rate": max(-10, min(int(settings.get("tts_rate") or 0), 10))}
    voice = _text(settings, "tts_voice")
    if voice:
        out["voice"] = voice
    return out


def key_lines(status):
    """(text, ok) per provider: "key set" or "key not set (VAR)", never a value."""
    known = {}
    for item in (status or {}).get("providers") or ():
        if isinstance(item, dict):
            known[item.get("id")] = item.get("key") is True
    lines = []
    for provider, label, var in PROVIDERS:
        if status is None:
            lines.append(("{}: {}".format(label, CHECKING), False))
        elif known.get(provider):
            lines.append(("{}: key set".format(label), True))
        else:
            lines.append(("{}: key not set ({})".format(label, var), False))
    return lines


def setx_help(env_var):
    """How to set a key on Windows."""
    return 'Windows: setx {} "<your key>", then restart Blender.'.format(env_var)


def totals_line(totals):
    """The session cost and latency per provider with answers."""
    parts = []
    for item in totals or ():
        answers = int(item.get("answers") or 0)
        if answers <= 0:
            continue
        parts.append("{} {} answer{}, ${:.4f}, {:.0f} ms each".format(
            LABELS.get(item.get("provider"), item.get("provider")), answers,
            "" if answers == 1 else "s", float(item.get("cost_usd") or 0.0),
            float(item.get("latency_ms") or 0.0) / answers))
    return "Session: " + "; ".join(parts) if parts else ""


def engine_line(name, engine):
    """(text, ok) for the voice input or output engine."""
    if not engine:
        return ("{}: {}".format(name, CHECKING), False)
    if engine.get("ready"):
        return ("{}: ready ({})".format(name, engine.get("engine", "")), True)
    return ("{}: {}".format(name, engine.get("problem") or "not ready"), False)
