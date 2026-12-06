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
        self._ready = []
        self._mismatch = False
        self._atexit = False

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
        return self._write({"type": "ping", "id": 0})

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
        if not self.is_running() and not self._start():
            self._fail(request_id, TEXT_NOT_FOUND)
            return request_id
        if self._mismatch:
            self._fail(request_id, TEXT_MISMATCH)
            return request_id
        self._pending[request_id] = self._clock()
        line = dict(obj)
        line["id"] = request_id
        if not self._write(line):
            self._pending.pop(request_id, None)
            self._fail(request_id, text_stopped(self._exit_code()))
        return request_id

    def ask(self, question, context):
        """Sends a question. Returns its id; the answer comes from poll()."""
        return self._request({"v": PROTOCOL_VERSION, "type": "ask",
                              "question": question, "context": context})

    def reset(self):
        """New chat: forgets the pending requests, then asks the core to clear
        its memory and guide. Returns the id of the reset_done reply."""
        self.drop_pending()
        return self._request({"type": "reset"})

    def drop_pending(self):
        """Forgets every pending request: a late reply to one is not returned."""
        dropped = set(self._pending)
        self._pending.clear()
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
        if self._mismatch:
            self._fail(request_id, TEXT_MISMATCH)
            return request_id
        self._pending[request_id] = self._clock()
        sent = self._write(
            {"v": PROTOCOL_VERSION, "id": request_id, "type": "ask",
             "question": question, "context": context}
        )
        if not sent:
            self._pending.pop(request_id, None)
            self._fail(request_id, text_stopped(self._exit_code()))
        return request_id

    def pending(self):
        """{request id: send time} of the requests without a reply."""
        return dict(self._pending)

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
                    events.append(_error(request_id, text_stopped(value)))
                self._pending.clear()
            elif value.get("type") == "pong":
                if value.get("protocol") != PROTOCOL_VERSION:
                    self._mismatch = True
                    for request_id in sorted(self._pending):
                        events.append(_error(request_id, TEXT_MISMATCH))
                    self._pending.clear()
                    # Stop the old core: the next ask starts the (rebuilt) binary again.
                    self.stop()
            elif not self._mismatch:
                request_id = value.get("id")
                if request_id is None:
                    events.append(_error(None, value.get("text", "Bad reply from the Rust core.")))
                elif self._pending.pop(request_id, None) is not None:
                    events.append({"kind": "reply", "id": request_id, "reply": value})
        now = self._clock()
        for request_id, sent in sorted(self._pending.items()):
            if now - sent > self.reply_timeout:
                del self._pending[request_id]
                events.append(_error(
                    request_id,
                    "No reply from the Rust core after {:g} s.".format(self.reply_timeout),
                ))
        return events

    def _fail(self, request_id, text):
        self._ready.append(_error(request_id, text))

    def _exit_code(self):
        proc = self._proc
        if proc is None:
            return "unknown"
        try:
            return proc.wait(timeout=1)
        except subprocess.TimeoutExpired:
            return "unknown"


def _error(request_id, text):
    return {"kind": "error", "id": request_id, "text": text}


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
