"""Client for the Rust core process: JSON lines over stdin/stdout.

No bpy here. Blender runs addon code on its UI thread, so ask() only writes
one line and returns. A reader thread puts each reply line on a queue; a
bpy.app.timers callback calls poll() to drain it. Only poll() and ask() run
on the Blender thread; the reader thread touches only the queue.
"""

import atexit
import itertools
import json
import os
import queue
import subprocess
import sys
import threading
import time

PROTOCOL_VERSION = 2
REPLY_TIMEOUT_S = 25.0

# Request types that wait longer than an ask: transcription runs whisper
# (core limit 60 s), a speech may last up to 120 s, and configure or a status
# with "cli" runs the CLI status calls (up to 10 s each, 4 calls).
TIMEOUTS_S = {"listen_stop": 75.0, "transcribe": 75.0, "speak": 130.0,
              "configure": 50.0, "status": 50.0}

# Replies that are not the last one for their request.
INTERIM_REPLIES = {("speak", "speaking"), ("ask", "answer_delta"), ("ask", "queued"),
                   ("configure", "status")}

TEXT_NOT_FOUND = "Rust core not found: set the Core path in the addon preferences."
TEXT_MISMATCH = "Core version mismatch: rebuild copilot-cli."


def text_stopped(code):
    return "Rust core stopped (exit code {}). Ask restarts it.".format(code)


def resolve_command(pref_path, env, addon_dir):
    """The core command: preference, else BLENDER_COPILOT_CORE, else addon bin/."""
    for candidate in ((pref_path or "").strip(), (env.get("BLENDER_COPILOT_CORE") or "").strip()):
        if candidate:
            return [candidate, "serve", "--stdio"]
    name = "copilot-cli.exe" if os.name == "nt" else "copilot-cli"
    bundled = os.path.join(addon_dir, "bin", name)
    if os.path.isfile(bundled):
        return [bundled, "serve", "--stdio"]
    return None


class CoreClient:
    """Starts the core, sends questions and collects replies by request id."""

    def __init__(self, command, reply_timeout=REPLY_TIMEOUT_S, clock=time.monotonic):
        self.command = command
        self.reply_timeout = reply_timeout
        self._clock = clock
        self._proc = None
        self._queue = queue.Queue()
        self._ids = itertools.count(1)
        self._pending = {}
        self._kinds = {}  # request id -> request type, while pending
        self._ready = []
        self._mismatch = False
        self._atexit = False
        self._paused = set()  # asks that wait in their session queue: no timeout
        self.features = []  # from the pong of the running core
        # Called with this client after each core start (configure, pre-warm).
        self.on_start = None

    # -- process life cycle -------------------------------------------------

    def is_running(self):
        return self._proc is not None and self._proc.poll() is None

    def _start(self):
        """Starts the core and sends a ping. Returns False if it cannot start."""
        if not self.command:
            return False
        kwargs = {}
        if sys.platform == "win32":
            kwargs["creationflags"] = getattr(subprocess, "CREATE_NO_WINDOW", 0)
        try:
            proc = subprocess.Popen(
                list(self.command),
                stdin=subprocess.PIPE,
                stdout=subprocess.PIPE,
                stderr=None,
                text=True,
                encoding="utf-8",
                bufsize=1,
                **kwargs,
            )
        except OSError:
            return False
        self._proc = proc
        self._mismatch = False
        # A new queue per process, so lines of an old process are never read.
        self._queue = queue.Queue()
        thread = threading.Thread(
            target=_read_lines, args=(proc, self._queue), name="copilot-core-reader", daemon=True
        )
        thread.start()
        if not self._atexit:
            atexit.register(self.stop)
            self._atexit = True
        self.features = []
        if not self._write({"type": "ping", "id": 0}):
            return False
        if self.on_start is not None:
            try:
                self.on_start(self)
            except Exception as exc:  # A hook error must not stop the ask.
                print("blender_copilot: core start hook error: {}".format(exc), file=sys.stderr)
        return True

    def ensure_started(self):
        """Starts the core when it does not run. False if it cannot start."""
        return self.is_running() or self._start()

    def has_feature(self, name):
        """True when the running core listed the feature in its pong."""
        return name in self.features

    def _write(self, obj):
        try:
            self._proc.stdin.write(json.dumps(obj) + "\n")
            self._proc.stdin.flush()
            return True
        except (OSError, ValueError, AttributeError):
            return False

    def stop(self):
        """Stops the core. Pending requests are dropped without an event."""
        proc, self._proc = self._proc, None
        self._pending.clear()
        self._kinds.clear()
        self._paused.clear()
        if proc is None:
            return
        try:
            proc.stdin.close()
        except OSError:
            pass
        try:
            proc.wait(timeout=2)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait()

    # -- requests -----------------------------------------------------------

    def _request(self, obj):
        """Sends one request with a new id. Returns the id; the reply comes
        from poll(), as a reply event or an error event."""
        request_id = next(self._ids)
        kind = obj.get("type", "")
        if not self.is_running() and not self._start():
            self._fail(request_id, TEXT_NOT_FOUND, kind)
            return request_id
        if self._mismatch:
            self._fail(request_id, TEXT_MISMATCH, kind)
            return request_id
        self._pending[request_id] = self._clock()
        self._kinds[request_id] = kind
        line = dict(obj)
        line["id"] = request_id
        if not self._write(line):
            self._forget(request_id)
            self._fail(request_id, text_stopped(self._exit_code()), kind)
        return request_id

    def _forget(self, request_id):
        self._pending.pop(request_id, None)
        self._paused.discard(request_id)
        return self._kinds.pop(request_id, "")

    def kind(self, request_id):
        """The type of a pending request ("ask", "speak", ...), or ""."""
        return self._kinds.get(request_id, "")

    def ask(self, question, context, llm=None, session=None):
        """Sends a question to a session by id, else to the session of llm
        ({"provider", "model", "access"} from Settings), else to the core's
        default. Returns its id; answer_delta and queued lines come first
        (interim), then the answer, from poll()."""
        line = {"v": PROTOCOL_VERSION, "type": "ask", "question": question, "context": context}
        if session:
            line["session"] = session
        elif llm:
            line["llm"] = dict(llm)
        return self._request(line)

    # -- sessions (core feature "sessions") ---------------------------------

    def configure(self, sessions):
        """Sends the session settings; the core checks the CLIs, then replies
        with a status line (interim), then "configured"."""
        return self._request({"type": "configure", "sessions": dict(sessions)})

    def session_open(self, provider, access, model, warm=False):
        """Opens (or finds) the session of a backend; the reply is "session"."""
        line = {"type": "session_open", "backend": {"provider": provider, "access": access},
                "warm": bool(warm)}
        if model:
            line["model"] = model
        return self._request(line)

    def session_list(self):
        """The sessions; the reply is "sessions"."""
        return self._request({"type": "session_list"})

    def session_clear(self, session):
        """Clear: empties the session's memory and restarts its context."""
        return self._request({"type": "session_clear", "session": session})

    def session_close(self, session):
        """Closes a session."""
        return self._request({"type": "session_close", "session": session})

    def warm(self, session):
        """Starts the session's process in the background."""
        return self._request({"type": "warm", "session": session})

    def warm_cancel(self, session):
        """Ends a warm-up, or a warm process with no turn."""
        return self._request({"type": "warm_cancel", "session": session})

    def stop_ask(self, ask_id):
        """Stop for one ask: its answer ends with "stopped"."""
        return self._request({"type": "stop", "ask": ask_id})

    def cli_check(self, kind):
        """One "Say OK." turn of a subscription CLI ("claude" or "codex")."""
        return self._request({"type": "cli_check", "kind": kind})

    def status(self, stt=None, cli=False):
        """The providers' key state and the voice engines' state; with cli the
        core checks the subscription CLIs again (a sign-in after start)."""
        return self._request({"type": "status", "stt": dict(stt or {}), "cli": bool(cli)})

    def listen_start(self, stt=None):
        """Starts recording the microphone; the reply is "listening"."""
        return self._request({"type": "listen_start", "stt": dict(stt or {})})

    def listen_stop(self):
        """Stops recording; the reply is a "transcript"."""
        return self._request({"type": "listen_stop"})

    def listen_cancel(self):
        """Drops the recording."""
        return self._request({"type": "listen_cancel"})

    def transcribe(self, path, stt=None):
        """Transcribes an audio file (file input mode)."""
        return self._request({"type": "transcribe", "file": path, "stt": dict(stt or {})})

    def speak(self, text, tts=None):
        """Speaks text; replies "speaking", then "spoken"."""
        return self._request({"type": "speak", "text": text, "tts": dict(tts or {})})

    def speak_stop(self):
        """Stops the speech."""
        return self._request({"type": "speak_stop"})

    def voices(self, tts=None):
        """Lists the voices of the speech engine."""
        return self._request({"type": "voices", "tts": dict(tts or {})})

    def reset(self):
        """New chat: forgets the pending requests, then asks the core to clear
        its memory and guide. Returns the id of the reset_done reply."""
        self.drop_pending()
        return self._request({"type": "reset"})

    def drop(self, request_ids):
        """Forgets these pending requests: a late reply to one is not returned."""
        dropped = set(request_ids)
        for request_id in dropped:
            self._forget(request_id)
        self._ready = [e for e in self._ready if e["id"] not in dropped]

    def drop_pending(self):
        """Forgets every pending request: a late reply to one is not returned."""
        dropped = set(self._pending)
        self._pending.clear()
        self._kinds.clear()
        self._ready = [e for e in self._ready if e["id"] not in dropped]

    def progress(self, guide, context):
        """Sends a fresh snapshot for the active guide."""
        return self._request({"type": "progress", "guide": guide, "context": context})

    def goto_step(self, guide, step, context):
        """Back or Next: goes to step (counted from 1) of the guide."""
        return self._request({"type": "guide_goto", "guide": guide, "step": step,
                              "context": context})

    def cancel_guide(self, guide):
        """Stops the guide."""
        return self._request({"type": "guide_cancel", "guide": guide})

    def pending(self, kinds=None):
        """{request id: send time} of the requests without a reply; with
        kinds, only requests of those types."""
        return {i: t for i, t in self._pending.items()
                if kinds is None or self._kinds.get(i) in kinds}

    def elapsed(self, request_id):
        """Seconds since the request was sent, or None if it is not pending."""
        sent = self._pending.get(request_id)
        return None if sent is None else self._clock() - sent

    def poll(self):
        """Drains the reply queue. Returns a list of event dicts:

        {"kind": "reply", "id": n, "reply": {...}} or
        {"kind": "error", "id": n or None, "text": "..."}.
        """
        events, self._ready = self._ready, []
        while True:
            try:
                kind, value = self._queue.get_nowait()
            except queue.Empty:
                break
            if kind == "exit":
                self._proc = None
                for request_id in sorted(self._pending):
                    events.append(_error(request_id, text_stopped(value),
                                         self._kinds.get(request_id, "")))
                self._pending.clear()
                self._kinds.clear()
            elif value.get("type") == "pong":
                self.features = list(value.get("features") or [])
                if value.get("protocol") != PROTOCOL_VERSION:
                    self._mismatch = True
                    for request_id in sorted(self._pending):
                        events.append(_error(request_id, TEXT_MISMATCH,
                                             self._kinds.get(request_id, "")))
                    self._pending.clear()
                    self._kinds.clear()
                    # Stop the old core: the next ask starts the (rebuilt) binary again.
                    self.stop()
            elif not self._mismatch:
                request_id = value.get("id")
                if request_id is None:
                    events.append(_error(None, value.get("text", "Bad reply from the Rust core.")))
                elif request_id in self._pending:
                    request = self._kinds.get(request_id, "")
                    reply_type = value.get("type")
                    if (request, reply_type) not in INTERIM_REPLIES:
                        self._forget(request_id)
                    elif reply_type == "queued":
                        self._paused.add(request_id)
                    else:
                        # A streamed line: the wait starts again.
                        self._paused.discard(request_id)
                        self._pending[request_id] = self._clock()
                    events.append({"kind": "reply", "id": request_id, "request": request,
                                   "reply": value})
        now = self._clock()
        for request_id, sent in sorted(self._pending.items()):
            if request_id in self._paused:
                continue
            request = self._kinds.get(request_id, "")
            limit = max(self.reply_timeout, TIMEOUTS_S.get(request, 0.0))
            if now - sent > limit:
                self._forget(request_id)
                events.append(_error(
                    request_id, "No reply from the Rust core after {:g} s.".format(limit),
                    request))
        return events

    def _fail(self, request_id, text, request=""):
        self._ready.append(_error(request_id, text, request))

    def _exit_code(self):
        proc = self._proc
        if proc is None:
            return "unknown"
        try:
            return proc.wait(timeout=1)
        except subprocess.TimeoutExpired:
            return "unknown"


def _error(request_id, text, request=""):
    return {"kind": "error", "id": request_id, "request": request, "text": text}


def _read_lines(proc, out):
    """Reader thread: one queue item per reply line, then ("exit", code)."""
    for line in proc.stdout:
        line = line.strip()
        if not line:
            continue
        try:
            value = json.loads(line)
        except json.JSONDecodeError:
            print("blender_copilot: skipped a bad line from the core: {!r}".format(line[:200]),
                  file=sys.stderr)
            continue
        if isinstance(value, dict):
            out.put(("line", value))
    out.put(("exit", proc.wait()))
