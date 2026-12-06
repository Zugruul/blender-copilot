"""Addon preferences: the core path, the LLM provider and model, voice input
and voice output. These are saved with Blender's preferences.

No API key is a preference. The core reads keys only from the environment
variables XAI_API_KEY, ANTHROPIC_API_KEY and OPENAI_API_KEY and reports only
whether each one is set. The subscription CLIs (Claude Code, Codex) sign in
by themselves; the core never reads their credential files and shows only
their status.
"""

import os

import bpy

from . import settings_model as sm


def _items(values):
    return [(v, v, "") for v in values]


def _backend_changed(self, context):
    from . import operators

    operators.settings_changed(backend=True)


def _sessions_changed(self, context):
    from . import operators

    operators.settings_changed()


def _speak_changed(self, context):
    if not self.speak_answers:
        from . import operators

        operators.stop_speaking()


def _voice_items(self, context):
    """The Voice drop-down items. Blender keeps pointers into the list it
    got last, so the list is replaced only when its content changes."""
    from . import operators

    items = sm.voice_items(operators.STATE.voices, getattr(self, "tts_voice", ""))
    fresh = [(i, name, tip, n) for n, (i, name, tip) in enumerate(items)]
    if fresh != operators.STATE.voice_items:
        operators.STATE.voice_items = fresh
    return operators.STATE.voice_items


def _voice_ids(self):
    """The item ids, built without touching the kept item list."""
    from . import operators

    return [i for i, _, _ in sm.voice_items(operators.STATE.voices,
                                             getattr(self, "tts_voice", ""))]


def _voice_get(self):
    chosen = getattr(self, "tts_voice", "") or sm.VOICE_DEFAULT
    ids = _voice_ids(self)
    return ids.index(chosen) if chosen in ids else 0


def _voice_set(self, value):
    ids = _voice_ids(self)
    if 0 <= value < len(ids):
        self.tts_voice = "" if ids[value] == sm.VOICE_DEFAULT else ids[value]


class CopilotPreferences(bpy.types.AddonPreferences):
    bl_idname = __package__

    core_path: bpy.props.StringProperty(
        name="Core path",
        description=(
            "Full path of copilot-cli (copilot-cli.exe on Windows). Empty: use the "
            "BLENDER_COPILOT_CORE environment variable, else bin/ in the addon folder"
        ),
        subtype="FILE_PATH",
        default="",
    )
    pulse: bpy.props.BoolProperty(
        name="Pulse",
        description="Animate the highlight ring and outlines while they show",
        default=True,
    )
    provider: bpy.props.EnumProperty(
        name="Provider",
        description="The LLM for open questions. Shortcut answers need no LLM",
        items=[(p, label, "Key from the {} environment variable".format(var))
               for p, label, var in sm.PROVIDERS],
        default=sm.DEFAULTS["provider"],
        update=_backend_changed,
    )
    model_xai: bpy.props.EnumProperty(
        name="Model", items=_items(sm.MODELS["xai"]), default=sm.DEFAULTS["model_xai"],
        update=_backend_changed)
    model_anthropic: bpy.props.EnumProperty(
        name="Model", items=_items(sm.MODELS["anthropic"]),
        default=sm.DEFAULTS["model_anthropic"], update=_backend_changed)
    model_openai: bpy.props.EnumProperty(
        name="Model", items=_items(sm.MODELS["openai"]), default=sm.DEFAULTS["model_openai"],
        update=_backend_changed)
    anthropic_access: bpy.props.EnumProperty(
        name="Access", description="How Copilot reaches Claude",
        items=sm.access_items("anthropic"), default="AUTO", update=_backend_changed)
    openai_access: bpy.props.EnumProperty(
        name="Access", description="How Copilot reaches OpenAI",
        items=sm.access_items("openai"), default="AUTO", update=_backend_changed)
    claude_path: bpy.props.StringProperty(
        name="Claude Code path",
        description="Path of the claude CLI. Empty: the known install folders, then PATH",
        subtype="FILE_PATH", default="", update=_sessions_changed)
    codex_path: bpy.props.StringProperty(
        name="Codex path",
        description="Path of the codex CLI. Empty: the known install folders, then PATH",
        subtype="FILE_PATH", default="", update=_sessions_changed)
    claude_model: bpy.props.EnumProperty(
        name="Claude Code model", items=_items(sm.CLAUDE_MODELS),
        default=sm.DEFAULTS["claude_model"], update=_backend_changed)
    codex_model: bpy.props.StringProperty(
        name="Codex model",
        description="A model of model/list on this machine. Empty: gpt-6-luna or "
                    "gpt-5.6-luna when listed, else the Codex default",
        default="", update=_backend_changed)
    prewarm: bpy.props.BoolProperty(
        name="Pre-warm on start",
        description="Start the session in the background, so the first answer comes faster",
        default=True, update=_sessions_changed)
    budget: bpy.props.IntProperty(
        name="Context budget (tokens)", description="The context budget of each session",
        default=sm.DEFAULTS["budget"], min=2000, max=32000, update=_sessions_changed)
    compact_pct: bpy.props.IntProperty(
        name="Auto-compact at (%)",
        description="Summarize the older turns at this share of the budget",
        default=sm.DEFAULTS["compact_pct"], min=50, max=95, update=_sessions_changed)
    keep_recent: bpy.props.IntProperty(
        name="Keep recent turns", description="Turns kept word for word at a compaction",
        default=sm.DEFAULTS["keep_recent"], min=1, max=8, update=_sessions_changed)
    idle_close_min: bpy.props.IntProperty(
        name="Close an idle session after (min)",
        description="End the process of an idle session; its memory stays",
        default=sm.DEFAULTS["idle_close_min"], min=5, max=60, update=_sessions_changed)
    max_live: bpy.props.IntProperty(
        name="Live sessions at most", description="The most session processes that run",
        default=sm.DEFAULTS["max_live"], min=1, max=4, update=_sessions_changed)
    listen_file: bpy.props.StringProperty(
        name="Listen input file",
        description="A WAV file that Listen transcribes instead of the microphone "
                    "(demos and tests). Empty: the microphone",
        subtype="FILE_PATH", default="")
    stt_model: bpy.props.EnumProperty(
        name="Speech model",
        description="The whisper.cpp model in the voice folder (scripts/fetch_voice.py)",
        items=[(v, label, "") for v, label in sm.STT_MODELS],
        default=sm.DEFAULTS["stt_model"],
    )
    mic_device: bpy.props.StringProperty(
        name="Microphone",
        description="The input device name. Empty: the first microphone (Windows) or the default",
        default="",
    )
    stt_language: bpy.props.StringProperty(
        name="Language", description="Spoken language code (en) or auto", default="en")
    max_seconds: bpy.props.IntProperty(
        name="Max length (s)", description="Recording stops after this many seconds",
        default=sm.DEFAULTS["max_seconds"], min=1, max=sm.MAX_SECONDS)
    ffmpeg_path: bpy.props.StringProperty(
        name="ffmpeg", description="Path of ffmpeg. Empty: the voice folder, then PATH",
        subtype="FILE_PATH", default="")
    whisper_path: bpy.props.StringProperty(
        name="whisper-cli", description="Path of whisper-cli. Empty: the voice folder, then PATH",
        subtype="FILE_PATH", default="")
    steps_view: bpy.props.EnumProperty(
        name="Steps view", description="How the steps of an answer show",
        items=[("STEP", "Step", "One step at a time, with Back and Next"),
               ("LIST", "List", "All steps as a numbered list"),
               ("BOTH", "Both", "The step card, then the full list")],
        default="STEP")
    speak_answers: bpy.props.BoolProperty(
        name="Speak answers",
        description="Speak answers: read each answer aloud with the system voice. Off: later "
                    "answers stay silent (Stop speech ends the one that plays)",
        default=False, update=_speak_changed)
    tts_voice: bpy.props.StringProperty(
        name="Voice name", description="The voice name. Empty: the system default", default="")
    tts_voice_pick: bpy.props.EnumProperty(
        name="Voice", description="The voice that speaks the answers",
        items=_voice_items, get=_voice_get, set=_voice_set)
    tts_rate: bpy.props.IntProperty(
        name="Rate", description="Speech rate, -10 (slow) to 10 (fast)", default=0,
        min=-10, max=10)

    def draw(self, context):
        from . import operators

        draw_settings(self.layout, self, operators.STATE.status, operators.STATE.totals)


def _lines(col, lines):
    for text, ok in lines:
        col.label(text=text, icon="CHECKMARK" if ok else "ERROR")


def draw_settings(layout, p, status, totals, voices=None, sessions=None):
    """The Settings popup and the Preferences page: p is the preferences."""
    box = layout.box()
    col = box.column(align=True)
    col.label(text="LLM for open questions", icon="LIGHT")
    col.prop(p, "provider")
    provider = p.provider if p.provider in sm.MODELS else sm.DEFAULTS["provider"]
    if provider in sm.CLIS:
        col.prop(p, provider + "_access")
    col.prop(p, "model_" + provider)
    line = sm.access_line(status, provider)
    if line:
        col.label(text=line, icon="INFO")
    lines = sm.key_lines(status)
    _lines(col, lines)
    for (text, ok), (_, _, var) in zip(lines, sm.PROVIDERS):
        if not ok and status is not None:
            col.label(text=sm.setx_help(var), icon="BLANK1")
    col.label(text="Keys come only from environment variables; Copilot never stores them.")
    col.label(text="Without a key, shortcut answers still work.")
    # A subscription item has no charge per answer: no dollar value (V7).
    line = sm.totals_line(totals)
    if line:
        col.label(text=line)

    box = layout.box()
    col = box.column(align=True)
    col.label(text="Subscription CLIs", icon="CONSOLE")
    _lines(col, sm.cli_lines(status))
    col.label(text="The CLIs sign in by themselves; Copilot never reads their sign-in files.")
    col.prop(p, "claude_path")
    col.prop(p, "claude_model")
    col.prop(p, "codex_path")
    col.prop(p, "codex_model")
    models = sm.codex_models(status)
    if models:
        col.label(text="Codex models here: " + ", ".join(models[:6]))
    for note in sm.session_notes(sessions):
        col.label(text=note, icon="INFO")
    row = col.row(align=True)
    for kind, label in sm.CLIS.values():
        op = row.operator("copilot.cli_check", text="Check " + label, icon="PLAY")
        op.kind = kind

    box = layout.box()
    col = box.column(align=True)
    col.label(text="Sessions", icon="OUTLINER_COLLECTION")
    for name in ("prewarm", "budget", "compact_pct", "keep_recent", "idle_close_min",
                 "max_live"):
        col.prop(p, name)

    box = layout.box()
    col = box.column(align=True)
    col.label(text="Core", icon="SETTINGS")
    col.prop(p, "core_path")
    col.prop(p, "pulse")

    voice = (status or {})
    box = layout.box()
    col = box.column(align=True)
    col.label(text="Voice input (Listen)", icon="REC")
    _lines(col, [sm.engine_line("Voice input", voice.get("stt") if status else None)])
    col.prop(p, "stt_model")
    col.prop(p, "mic_device")
    col.prop(p, "stt_language")
    col.prop(p, "max_seconds")
    col.prop(p, "ffmpeg_path")
    col.prop(p, "whisper_path")
    col.prop(p, "listen_file")

    box = layout.box()
    col = box.column(align=True)
    col.label(text="Voice output", icon="SPEAKER")
    _lines(col, [sm.engine_line("Voice output", voice.get("tts") if status else None)])
    col.prop(p, "speak_answers")
    row = col.row(align=True)
    row.prop(p, "tts_voice_pick")
    row.operator("copilot.list_voices", text="", icon="FILE_REFRESH")
    row.operator("copilot.test_voice", text="", icon="PLAY_SOUND")
    _, note = sm.chosen_voice({"tts_voice": getattr(p, "tts_voice", "")}, voices)
    if note:
        col.label(text=note, icon="ERROR")
    col.prop(p, "tts_rate")
    layout.operator("copilot.refresh_status", icon="FILE_REFRESH")


def addon_prefs(context):
    """The preferences object, or None when the addon preferences are missing."""
    preferences = getattr(context, "preferences", None)
    addon = preferences.addons.get(__package__) if preferences is not None else None
    return addon.preferences if addon else None


# The file path settings: the file browser may write a blend-relative path
# ("//..."), which no child process can open as typed.
PATH_SETTINGS = ("claude_path", "codex_path", "listen_file", "ffmpeg_path", "whisper_path")


def read_settings(p):
    """The Settings values of the preferences object p, with absolute paths."""
    out = dict(sm.DEFAULTS)
    if p is None:
        return out
    for name, default in sm.DEFAULTS.items():
        value = getattr(p, name, default)
        if isinstance(value, type(default)):
            out[name] = value
    for name in PATH_SETTINGS:
        value = str(out.get(name) or "").strip()
        if value:
            out[name] = bpy.path.abspath(value)
    return out


def settings(context):
    """The Settings values as a dict; the defaults when they cannot be read."""
    return read_settings(addon_prefs(context))


def set_speak_answers(context, value):
    p = addon_prefs(context)
    if p is not None:
        p.speak_answers = bool(value)


def core_path(context):
    """The Core path preference as an absolute path, or "" when empty.

    The file browser may write a blend-relative path ("//...") or the user may
    type "~"; subprocess cannot start either as typed.
    """
    addon = context.preferences.addons.get(__package__)
    value = (addon.preferences.core_path if addon else "").strip()
    if not value:
        return ""
    return os.path.expanduser(bpy.path.abspath(value))


CLASSES = [CopilotPreferences]


def pulse_enabled(context):
    """The Pulse preference; on when the addon preferences cannot be read."""
    addon = context.preferences.addons.get(__package__)
    if addon is None:
        return True
    return bool(getattr(addon.preferences, "pulse", True))
