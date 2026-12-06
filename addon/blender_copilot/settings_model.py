"""The Settings data without bpy: providers, models, access, sessions,
voice options and the status lines of the Settings popup.

API keys never pass through the addon. The core reads them from environment
variables and reports only whether each one is set. For the subscription
CLIs the core reports only a version call and the sign-in state; it never
reads a CLI credential file.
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

# The subscription CLI of each provider that has one: (kind, label).
CLIS = {"anthropic": ("claude", "Claude Code"), "openai": ("codex", "Codex")}
CLAUDE_MODELS = ("haiku", "sonnet", "opus")

# (name, low, high) of the numeric session settings, as the core clamps them.
SESSION_RANGES = (
    ("budget", 2000, 32000),
    ("compact_pct", 50, 95),
    ("keep_recent", 1, 8),
    ("idle_close_min", 5, 60),
    ("max_live", 1, 4),
)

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
    "listen_file": "",
    "steps_view": "STEP",
    "anthropic_access": "AUTO",
    "openai_access": "AUTO",
    "claude_path": "",
    "codex_path": "",
    "claude_model": "haiku",
    "codex_model": "",
    "prewarm": True,
    "budget": 6000,
    "compact_pct": 70,
    "keep_recent": 3,
    "idle_close_min": 15,
    "max_live": 3,
}

LABELS = {p[0]: p[1] for p in PROVIDERS}


def access_items(provider):
    """The items of a provider's access picker; AUTO first (the default)."""
    items = [("AUTO", "Auto", "An API key when its variable is set, else the signed-in "
                              "subscription CLI, else the API key path"),
             ("API", "API key", "Pay through the API key from the environment variable")]
    if provider in CLIS:
        label = CLIS[provider][1]
        items.append(("CLI", "Subscription ({})".format(label),
                      "Use the signed-in {} subscription".format(label)))
    return items


def _access(settings, provider):
    if provider not in CLIS:
        return "api"
    value = str(settings.get(provider + "_access") or "AUTO").upper()
    return value.lower() if value in ("AUTO", "API", "CLI") else "auto"


def _provider(settings):
    provider = settings.get("provider")
    return provider if provider in MODELS else DEFAULTS["provider"]


def _api_model(settings, provider):
    model = settings.get("model_" + provider)
    return model if model in MODELS[provider] else MODELS[provider][0]


def _cli_model(settings, provider):
    if provider == "anthropic":
        model = _text(settings, "claude_model")
        return model if model in CLAUDE_MODELS else "haiku"
    return _text(settings, "codex_model")


def session_target(settings):
    """(provider, access, model) of the chosen backend; model "" leaves the
    choice to the core (the Codex model/list rule)."""
    provider = _provider(settings)
    access = _access(settings, provider)
    if access == "cli":
        return provider, access, _cli_model(settings, provider)
    return provider, access, _api_model(settings, provider)


def llm_field(settings):
    """The "llm" field of an ask: the chosen provider, its access and model."""
    provider, access, model = session_target(settings)
    out = {"provider": provider, "access": access}
    if model:
        out["model"] = model
    return out


def session_settings(settings):
    """The "sessions" field of configure, clamped like the core does."""
    out = {
        "anthropic_access": _access(settings, "anthropic"),
        "openai_access": _access(settings, "openai"),
        "claude_path": _text(settings, "claude_path"),
        "codex_path": _text(settings, "codex_path"),
        "claude_model": _cli_model(settings, "anthropic"),
        "codex_model": _text(settings, "codex_model"),
        "prewarm": bool(settings.get("prewarm", True)),
    }
    for name, low, high in SESSION_RANGES:
        try:
            value = int(settings.get(name, DEFAULTS[name]))
        except (TypeError, ValueError):
            value = DEFAULTS[name]
        out[name] = max(low, min(value, high))
    return out


def cli_lines(status):
    """(text, ok) per subscription CLI: its status text and version."""
    known = {}
    for item in (status or {}).get("cli") or ():
        if isinstance(item, dict):
            known[item.get("kind")] = item
    lines = []
    for kind, label in CLIS.values():
        item = known.get(kind)
        if status is None or item is None:
            lines.append(("{}: {}".format(label, CHECKING), False))
            continue
        text = item.get("text") or "not found"
        version = item.get("version")
        ok = bool(item.get("found") and item.get("signed_in") and item.get("on_subscription"))
        lines.append(("{}: {}{}".format(label, text, ", " + version if version and ok else ""),
                      ok))
    return lines


def access_line(status, provider):
    """What a provider's access resolved to, for example "Uses: Auto:
    Subscription (Claude Code)"; "" when the core did not say."""
    for item in (status or {}).get("access") or ():
        if isinstance(item, dict) and item.get("provider") == provider and item.get("label"):
            return "Uses: " + item["label"]
    return ""


def codex_models(status):
    """The Codex models of this machine, from the status of a warm session."""
    for item in (status or {}).get("cli") or ():
        if isinstance(item, dict) and item.get("kind") == "codex":
            return list(item.get("models") or [])
    return []


def queue_line(position):
    """The panel line of an ask that waits in its session queue."""
    return "Waiting for the answer in front ({})".format(position)


def session_line(info, compact_pct=None):
    """The status line of a session under the drop-down, for example
    "Busy · 1 waiting · 3 turns · 1,400 / 6,000 tokens · compact at 70 % ·
    TTFT last 1.05 s"."""
    parts = [(info.get("state") or "cold").capitalize()]
    if info.get("queued"):
        parts.append("{} waiting".format(info["queued"]))
    parts.append("{} turns".format(info.get("turns", 0)))
    if info.get("budget"):
        parts.append("{:,} / {:,} tokens".format(info.get("context_tokens", 0), info["budget"]))
    pct = info.get("compact_pct", compact_pct)
    if pct:
        parts.append("compact at {} %".format(pct))
    if info.get("ttft_ms_last"):
        parts.append("TTFT last {:.2f} s".format(info["ttft_ms_last"] / 1000.0))
    return " · ".join(parts)


def session_notes(sessions):
    """The notes of the sessions (for example a Codex model fallback)."""
    return [item["note"] for item in sessions or () if item.get("note")]


def session_items(sessions):
    """The session drop-down items: (id, label, description); the state is
    added when the session is not ready."""
    items = []
    for item in sessions or ():
        state = item.get("state") or ""
        label = item.get("label") or item.get("session")
        if state and state not in ("ready", "cold", "busy"):
            label = "{} ({})".format(label, state)
        items.append((item["session"], label, item.get("reason") or state))
    return items or [("NONE", "No session yet", "Ask a question or press +")]


def _sentence_end(text, i):
    """True when text[i] ends a sentence: . ! ? before a space or the end,
    and not the dot of a number like "1." or "4.5"."""
    c = text[i]
    if c not in ".!?":
        return False
    after = text[i + 1:i + 2]
    if after and not after.isspace():
        return False
    if c == "." and i > 0 and text[i - 1].isdigit():
        return False
    return bool(after)


def cut_sentences(text):
    """(full sentences, rest): cut at . ! ? or a line end, outside numbers.
    A sentence at the very end of the text counts as full only for ! and ?
    or when the text ends a line."""
    done = []
    start = 0
    for i, c in enumerate(text):
        if c == "\n" or _sentence_end(text, i):
            piece = text[start:i + (0 if c == "\n" else 1)].strip()
            if piece:
                done.append(piece)
            start = i + 1
    rest = text[start:]
    if rest.strip() and rest.rstrip()[-1:] in ("!", "?"):
        done.append(rest.strip())
        rest = ""
    return done, rest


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


VOICE_DEFAULT = "DEFAULT"
TEST_SENTENCE = "Hello, this is the Copilot voice."


def voice_items(voices, chosen):
    """(id, name, description) of the Voice drop-down: System default first,
    then the voices of the speech engine. A chosen voice that is gone still
    shows, marked, so the choice does not change by itself."""
    items = [(VOICE_DEFAULT, "System default", "The default voice of the system")]
    for name in voices or ():
        items.append((name, name, "Speak with " + name))
    if chosen and chosen not in (voices or ()):
        label = chosen + " (not installed)" if voices else chosen
        items.append((chosen, label, "The chosen voice"))
    return items


def chosen_voice(settings, voices):
    """(voice for speech or None, note or None). A chosen voice that the
    known voice list does not have falls back to the system default."""
    voice = _text(settings, "tts_voice")
    if not voice:
        return None, None
    if voices and voice not in voices:
        return None, "Voice {} is not installed: the system default speaks.".format(voice)
    return voice, None


def tts_options(settings, voices=None):
    """The "tts" field of speak and voices (the fallback voice when the
    chosen one is not installed)."""
    out = {"rate": max(-10, min(int(settings.get("tts_rate") or 0), 10))}
    voice, _ = chosen_voice(settings, voices)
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
    """The session cost and latency per provider and access with answers. A
    subscription item (access cli) has no charge per answer, so it has no
    dollar value; an API item keeps its cost."""
    parts = []
    for item in totals or ():
        answers = int(item.get("answers") or 0)
        if answers <= 0:
            continue
        cli = item.get("access") == "cli"
        cost = "" if cli else ", ${:.4f}".format(float(item.get("cost_usd") or 0.0))
        parts.append("{}{} {} answer{}{}, {:.0f} ms each".format(
            LABELS.get(item.get("provider"), item.get("provider")),
            " subscription" if cli else "", answers,
            "" if answers == 1 else "s", cost,
            float(item.get("latency_ms") or 0.0) / answers))
    return "Session: " + "; ".join(parts) if parts else ""


def engine_line(name, engine):
    """(text, ok) for the voice input or output engine."""
    if not engine:
        return ("{}: {}".format(name, CHECKING), False)
    if engine.get("ready"):
        return ("{}: ready ({})".format(name, engine.get("engine", "")), True)
    return ("{}: {}".format(name, engine.get("problem") or "not ready"), False)
