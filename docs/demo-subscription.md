# Demo recording with the subscription backend and voice

Use this procedure to record the beginner demo on a machine that has no API key. Claude
Code must be installed and signed in (`claude` once, in a terminal). Copilot never reads
the Claude Code sign-in files. It only runs `claude --version` and `claude auth status`.

## 1. Pick the Claude Code session by script

In the Blender Python console, or in a script that you give with `blender --python`:

```python
import bpy
bpy.ops.copilot.use_session(provider="anthropic", access="cli", model="haiku")
```

This operator does these steps:

1. It sets Settings > Provider to Anthropic and Access to "Subscription (Claude Code)".
2. It sets the Claude Code model.
3. It sends the session settings to the core.
4. It opens the "Claude Code · haiku" session and warms it in the background.

The panel drop-down then shows the session. For Codex, use
`provider="openai", access="cli", model=""`. An empty model lets Codex choose from its
`model/list`.

## 2. Ask by voice from a WAV file

Set Settings > Voice input (Listen) > **Listen input file** to a WAV file, or use a script:

```python
prefs = bpy.context.preferences.addons["blender_copilot"].preferences
prefs.listen_file = "/path/to/question.wav"
prefs.speak_answers = True
```

When a file is set, **Listen** transcribes that file instead of the microphone. Then
Listen sends the text as the question. Clear the field to use the microphone again.
With **Speak answers** on, Copilot speaks each sentence as soon as it has streamed.

## 3. Check the backend before you record

- Settings > Subscription CLIs shows "Claude Code: signed in (<plan>), <version>".
- **Check Claude Code** runs one "Say OK." turn and shows its time to first token.
- `copilot-cli perf --backends claude` prints the TTFT table (see docs/perf-ttft.md).
