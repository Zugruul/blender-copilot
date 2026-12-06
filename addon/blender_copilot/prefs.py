"""Addon preferences: the core path, the LLM provider and model, voice input
and voice output. These are saved with Blender's preferences.

No API key is a preference. The core reads keys only from the environment
variables XAI_API_KEY, ANTHROPIC_API_KEY and OPENAI_API_KEY and reports only
whether each one is set.
"""

import os

import bpy

from . import settings_model as sm


def _items(values):
    return [(v, v, "") for v in values]


def _speak_changed(self, context):
    if not self.speak_answers:
        from . import operators

        operators.stop_speaking()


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
    )
    model_xai: bpy.props.EnumProperty(
        name="Model", items=_items(sm.MODELS["xai"]), default=sm.DEFAULTS["model_xai"])
    model_anthropic: bpy.props.EnumProperty(
        name="Model", items=_items(sm.MODELS["anthropic"]),
        default=sm.DEFAULTS["model_anthropic"])
    model_openai: bpy.props.EnumProperty(
        name="Model", items=_items(sm.MODELS["openai"]), default=sm.DEFAULTS["model_openai"])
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
    speak_answers: bpy.props.BoolProperty(
        name="Speak answers", description="Read each answer aloud with the system voice",
        default=False, update=_speak_changed)
    tts_voice: bpy.props.StringProperty(
        name="Voice", description="The voice name. Empty: the system default", default="")
    tts_rate: bpy.props.IntProperty(
        name="Rate", description="Speech rate, -10 (slow) to 10 (fast)", default=0,
        min=-10, max=10)

    def draw(self, context):
        from . import operators

        draw_settings(self.layout, self, operators.STATE.status, operators.STATE.totals)


def _lines(col, lines):
    for text, ok in lines:
        col.label(text=text, icon="CHECKMARK" if ok else "ERROR")


def draw_settings(layout, p, status, totals, voices=None):
    """The Settings popup and the Preferences page: p is the preferences."""
    box = layout.box()
    col = box.column(align=True)
    col.label(text="LLM for open questions", icon="LIGHT")
    col.prop(p, "provider")
    provider = p.provider if p.provider in sm.MODELS else sm.DEFAULTS["provider"]
    col.prop(p, "model_" + provider)
    lines = sm.key_lines(status)
    _lines(col, lines)
    for (text, ok), (_, _, var) in zip(lines, sm.PROVIDERS):
        if not ok and status is not None:
            col.label(text=sm.setx_help(var), icon="BLANK1")
    col.label(text="Keys come only from environment variables; Copilot never stores them.")
    col.label(text="Without a key, shortcut answers still work.")
    line = sm.totals_line(totals)
    if line:
        col.label(text=line)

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

    box = layout.box()
    col = box.column(align=True)
    col.label(text="Voice output", icon="SPEAKER")
    _lines(col, [sm.engine_line("Voice output", voice.get("tts") if status else None)])
    col.prop(p, "speak_answers")
    row = col.row(align=True)
    row.prop(p, "tts_voice")
    row.operator("copilot.list_voices", text="", icon="VIEWZOOM")
    if voices:
        col.label(text="Voices: " + ", ".join(voices[:8]))
    col.prop(p, "tts_rate")
    layout.operator("copilot.refresh_status", icon="FILE_REFRESH")


def addon_prefs(context):
    """The preferences object, or None when the addon preferences are missing."""
    preferences = getattr(context, "preferences", None)
    addon = preferences.addons.get(__package__) if preferences is not None else None
    return addon.preferences if addon else None


def settings(context):
    """The Settings values as a dict; the defaults when they cannot be read."""
    p = addon_prefs(context)
    out = dict(sm.DEFAULTS)
    if p is None:
        return out
    for name, default in sm.DEFAULTS.items():
        value = getattr(p, name, default)
        if isinstance(value, type(default)):
            out[name] = value
    return out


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
