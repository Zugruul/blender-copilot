# Plan addendum: voice and chat UX for v2

Date: 2026-12-06. Lane: blender-copilot-v2, branch feat/v2. This addendum adds to the v2 plan. The rules of the plan stay: Rust core per the Google Rust style guide, `forbid(unsafe_code)`, Python only in the addon, tests first, no native build step that breaks the gate.

## TL;DR

- Speech to text (STT) is local. A portable ffmpeg records the microphone to a 16 kHz mono WAV. The whisper.cpp CLI (`whisper-cli`) turns the WAV into text with the ggml model `base.en` (148 MB).
- Text to speech (TTS) uses the voice of the operating system. Windows: System.Speech (SAPI) through PowerShell; nothing to install. Linux: `espeak-ng` when it is installed.
- The Rust core runs every audio process as a child process with a time limit. The core gets no new crate and no native build step.
- The addon owns only the buttons and the state it shows: Listen, Send, the TTS toggle and Settings.
- The panel is chat-style: answers on top, the input row at the bottom.
- Settings shows the key status (set or not set, never the value). A key typed in Settings stays in memory for this Blender session only. It goes to the core through the environment of the core process.
- A file input mode (`transcribe` with a WAV path) and a file output mode (`speak` with `out_file`) let a script test voice in and out without a microphone or speakers.
- When a tool is missing (no microphone, no ffmpeg, no whisper-cli, no model, no TTS engine), the panel shows a clear message. Typing still works.

## 1. Choices and why

| Topic | Choice | Why | Rejected |
|---|---|---|---|
| STT engine | whisper.cpp CLI, official release build, as a child process | Runs offline at $0. A release zip has the binary, so we build no native code. The gate stays pure Rust and Python. | `whisper-rs` (needs cmake and a C++ toolchain in the gate); faster-whisper (needs a Python with CTranslate2 inside Blender); an HTTP STT API (needs a second key; xAI gives no STT endpoint that we use) |
| Recording | ffmpeg as a child process: `dshow` on Windows, `pulse` on Linux, `avfoundation` on macOS | Records a microphone on all three systems with the same command shape. The validation lane already uses a portable ffmpeg. | A Rust audio crate such as `cpal` (native build, ALSA headers on Linux); Blender's `aud` module (it plays sound but does not record) |
| Model | `ggml-base.en.bin` by default; `tiny.en` and `small.en` as options | base.en is accurate enough for short commands and runs in about 1 s for 5 s of speech on a laptop CPU. | `small.en` as the default (488 MB, about 3 times slower) |
| TTS on Windows | System.Speech through `powershell.exe`, text on stdin | Built into Windows 10 and 11; it has voices with no download. The text goes on stdin, so no text reaches a command line. | An API voice (cost, a key, network) |
| TTS on Linux | `espeak-ng` from PATH | A small package that most distributions have | Piper (a model download for a nice-to-have) |
| Key entry | An operator dialog with a `PASSWORD` property that has `SKIP_SAVE`, and an operator that is not `REGISTER` | Blender saves no `SKIP_SAVE` operator property and logs no operator that is not `REGISTER`. The value goes to a Python variable and the property is cleared. | A property in AddonPreferences or on WindowManager (Blender can save both) |

## 2. Downloads (pinned, SHA-256 checked)

`scripts/fetch_voice.py` downloads into a folder that git ignores (default `.voice/` in the repo; the user can give another folder). It checks each SHA-256 and removes a file whose checksum is wrong.

| File | Source | Size | SHA-256 |
|---|---|---|---|
| `whisper-bin-x64.zip` (Windows x64, has `whisper-cli.exe`) | github.com/ggml-org/whisper.cpp releases, tag `b5907` | 9,168,428 B | `ecca07b277d943e9b9f4712856a144b857271a6b333104e511e1988e80db582b` |
| `whisper-bin-ubuntu-x64.tar.gz` (Linux x64) | same tag `b5907` | 10,413,708 B | `a6199027fe5b4239c84171d2bca4c0ff44ec86a515494d5a39b237b212d429bd` |
| `ggml-base.en.bin` (default model) | huggingface.co/ggerganov/whisper.cpp | 147,964,211 B | `a03779c86df3323075f5e796cb2ce5029f00ec8869eee3fdfb897afe36c6d002` |
| `ggml-tiny.en.bin` | same | 77,704,715 B | `921e4cf8686fdd993dcd081a5da5b6c365bfde1162e72b08d75ac75289920b1f` |
| `ggml-small.en.bin` | same | 487,614,201 B | `c6138d6d58ecc8322097e0f987c32f1be8bb0a18532a3f88f734d1bbf9c41e5d` |
| `ffmpeg-9.1-essentials_build.zip` (Windows) | github.com/GyanD/codexffmpeg releases, tag `9.1` | 119,467,219 B | `b9bbbb3acece000cbeec994f856649354e52c773807841e78908374b24d658fd` |

On Linux, ffmpeg comes from the package manager (`apt install ffmpeg`).

The core looks for each tool in this order:

1. The path in Settings.
2. The voice folder: `BLENDER_COPILOT_VOICE_DIR`, else `%LOCALAPPDATA%\blender-copilot\voice` on Windows or `~/.local/share/blender-copilot/voice` on Linux.
3. PATH.

## 3. Protocol additions (protocol 2, additive)

Each request accepts `v` with the rules of protocol 2. The new types do not change `PROTOCOL_VERSION`: an old core answers them with `bad_request` (an unknown type), and the addon then shows "voice needs a newer core".

| Request | Reply |
|---|---|
| `{"type":"status","id":n,"stt":{...},"tts":{...}}` | `status`: `key` (bool), `stt {ready, engine, problem}`, `tts {ready, engine, problem}` |
| `{"type":"listen_start","id":n,"stt":{...}}` | `listening` at once, or an error |
| `{"type":"listen_stop","id":n}` | `transcript {text, audio_ms, latency_ms}` from a worker thread, or an error |
| `{"type":"listen_cancel","id":n}` | `listen_cancelled` |
| `{"type":"transcribe","id":n,"file":"C:\\a.wav","stt":{...}}` | `transcript`, or an error (file input mode) |
| `{"type":"speak","id":n,"text":"...","tts":{...}}` | `speaking` at once; `spoken {cancelled}` when the speech ends |
| `{"type":"speak_stop","id":n}` | `speak_stopped` |
| `{"type":"voices","id":n,"tts":{...}}` | `voices {voices: [names]}` |

`stt` options: `ffmpeg`, `whisper`, `model` (a path, or a name such as `base.en`), `device`, `language` (default `en`), `max_seconds` (default 30, at most 60). `tts` options: `voice`, `rate` (-10 to 10), `out_file` (write a WAV, do not play).

New error codes: `stt_unavailable`, `no_microphone`, `stt_failed`, `stt_timeout`, `listen_busy`, `tts_unavailable`, `tts_failed`. Each message says what is missing and what to do.

Time limits: recording `max_seconds`, then the core stops it; whisper 60 s; ffmpeg device list 10 s; TTS 120 s; ffmpeg stop 3 s, then kill.

## 4. Addon

- Panel order, top to bottom: guide box (when a guide is active), messages, "Thinking" lines, listen or voice status line, input row (`question` field, **Send**, **Listen** toggle, speaker toggle for TTS), tool row (**Settings**, **New chat**, **Ask here**, **Clear highlight**).
- Listen pressed: the addon sends `listen_start`; the button shows as pressed with "Listening… 3 s". Pressed again: `listen_stop`; then "Transcribing…". The transcript goes into the question field and is sent as a question. A second press while it waits is ignored.
- TTS on: each copilot answer (router or LLM) is sent as `speak`. A new question, a new Listen and TTS off send `speak_stop`. The core speaks only the answer text: it removes markdown, links and highlight lines.
- Settings button: a popup with the key status, **Set key for this session** and **Forget session key**, help to set `XAI_API_KEY` on Windows (`setx XAI_API_KEY "<key>"`, or System Properties > Environment Variables, then restart Blender), Core path, STT options (engine on or off, model, device, language, ffmpeg path, whisper path, voice folder), TTS options (on or off, voice, rate), and **Check voice** (sends `status`).
- A key set in Settings restarts the core with `XAI_API_KEY` in the environment of the child process only. The conversation memory starts again; the panel says so.

## 5. Tests (all run without Blender, a microphone or speakers)

- Core: command lines for ffmpeg (each platform, with and without a device), the dshow device list parser, whisper-cli arguments and output parser, PowerShell and espeak-ng command lines with the rate map, speakable text, tool lookup order, a runner with a time limit (a child that sleeps is killed; a missing binary gives `stt_unavailable`), protocol round trips for every new type.
- CLI: `serve` answers `status` and `transcribe` with a fake whisper script (Unix tests).
- Addon: chat layout order, Listen state machine, TTS stop on a new question, Settings draw, key status text, the session key in the core environment only, no key in any saved property or log.
- Real-Blender smoke: layout order, Settings opens, key status "not set" with nothing leaked, Listen with no device shows the clear message, TTS toggle, the key not in a saved userpref or `.blend` after Set key.

## 6. Out of scope (later)

An HTTP STT or TTS API, push-to-talk with a held key, wake words, streaming transcripts, Piper voices, a voice for a non-English language in the default setup.
