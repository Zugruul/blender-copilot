"""A fake Rust core for the CoreClient tests: JSON lines on stdin/stdout.

Usage: fake_core.py <mode>
  echo         pong protocol 2; each request answered at once
  reverse      pong; asks answered in pairs, the second one first
  exit_on_ask  pong; exit code 3 on the first ask
  old          pong with protocol 1 (a PoC core)
  bad_json     pong; a bad line for each ask, no answer
  silent       pong; never answers an ask
  delayed      pong; each ask answered after 0.3 s
  slow_voice   pong; listen_stop answered after 0.3 s
  stream       pong with the session features; each ask: 3 answer_delta
               lines, then the answer
  slow_stream  like stream, with 0.2 s between deltas (5 deltas)
  queued       each ask: queued (position 1), 0.6 s with no line, then a
               delta and the answer

Every mode answers the session requests: configure -> status, then configured
(like the core, which checks the CLIs on a worker),
session_open -> session, session_list -> sessions, session_clear ->
session_cleared, session_close -> session_closed, warm and warm_cancel ->
session, stop -> stopping, cli_check -> cli_check.

Every mode answers the voice and status requests like the real core with
no voice tools problems: status, listen_start -> listening, listen_stop ->
transcript "how do I bevel", listen_cancel, transcribe, speak -> speaking
then spoken, speak_stop, voices.

Every reply echoes the request as "request", so tests can read the line
the client sent.
"""

import json
import sys
import time


def send(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()


def answer(req):
    send({"v": 2, "id": req["id"], "type": "answer", "source": "router",
          "text": "answer to " + req["question"],
          "highlight": {"kind": "key", "keys": ["E"]},
          "memory": {"turns": 1, "tokens": 10, "budget": 1200},
          "request": req,
          "usage": {"latency_ms": 0.1, "input_tokens": 0, "output_tokens": 0,
                    "cached_input_tokens": 0, "reasoning_tokens": 0, "cost_usd": 0.0}})


VOICE = {
    "status": lambda r: [{"type": "status", "id": r["id"], "providers": [
        {"id": "xai", "label": "xAI (Grok)", "env_var": "XAI_API_KEY", "key": False,
         "default_model": "grok-4.3", "models": ["grok-4.3", "grok-4.7"]}],
        "stt": {"ready": True, "engine": "whisper.cpp"},
        "tts": {"ready": True, "engine": "espeak-ng"}}],
    "listen_start": lambda r: [{"type": "listening", "id": r["id"]}],
    "listen_stop": lambda r: [{"type": "transcript", "id": r["id"], "text": "how do I bevel",
                               "audio_ms": 1200.0, "latency_ms": 300.0}],
    "listen_cancel": lambda r: [{"type": "listen_cancelled", "id": r["id"]}],
    "transcribe": lambda r: [{"type": "transcript", "id": r["id"], "text": "from a file",
                              "latency_ms": 300.0}],
    "speak": lambda r: [{"type": "speaking", "id": r["id"]},
                        {"type": "spoken", "id": r["id"], "cancelled": False}],
    "speak_stop": lambda r: [{"type": "speak_stopped", "id": r["id"]}],
    "voices": lambda r: [{"type": "voices", "id": r["id"], "voices": ["en-us", "af"]}],
}


SESSIONS = {
    "configure": lambda r: [{"type": "status", "id": r["id"], "providers": [], "cli": [
        {"kind": "claude", "found": True, "signed_in": True, "on_subscription": True,
         "text": "signed in (max)"}], "access": []},
        {"type": "configured", "id": r["id"], "access": []}],
    "session_open": lambda r: [{"type": "session", "id": r["id"], "session": "s1",
                                "label": "Claude Code · haiku", "state": "warming",
                                "existing": False}],
    "session_list": lambda r: [{"type": "sessions", "id": r["id"], "sessions": [
        {"session": "s1", "label": "Claude Code · haiku", "state": "ready", "active": True,
         "backend": {"provider": "anthropic", "access": "cli"}, "model": "haiku",
         "turns": 0, "queued": 0}]}],
    "session_clear": lambda r: [{"type": "session_cleared", "id": r["id"],
                                 "session": r["session"]}],
    "session_close": lambda r: [{"type": "session_closed", "id": r["id"],
                                 "session": r["session"]}],
    "warm": lambda r: [{"type": "session", "id": r["id"], "session": r["session"],
                        "label": "Claude Code · haiku", "state": "warming", "existing": True}],
    "warm_cancel": lambda r: [{"type": "session", "id": r["id"], "session": r["session"],
                               "label": "Claude Code · haiku", "state": "cold",
                               "existing": True}],
    "stop": lambda r: [{"type": "stopping", "id": r["id"], "ask": r["ask"], "found": True}],
    "cli_check": lambda r: [{"type": "cli_check", "id": r["id"], "kind": r["kind"], "ok": True,
                             "text": "OK", "ttft_ms": 600.0}],
}

STREAM_MODES = ("stream", "slow_stream", "queued")


def delta(req, text):
    send({"type": "answer_delta", "id": req["id"], "session": "s1", "text": text})


def main():
    mode = sys.argv[1]
    held = []
    for line in sys.stdin:
        req = json.loads(line)
        kind = req["type"]
        if kind == "ping":
            pong = {"type": "pong", "id": req.get("id"), "version": "0.2.0",
                    "protocol": 1 if mode == "old" else 2, "min_protocol": 1}
            if mode in STREAM_MODES:
                pong["features"] = ["stream", "sessions", "cli"]
            send(pong)
            continue
        if kind in SESSIONS:
            for reply in SESSIONS[kind](req):
                reply["request"] = req
                send(reply)
            continue
        if kind == "reset":
            send({"type": "reset_done", "id": req.get("id"), "request": req})
            continue
        if kind in ("progress", "guide_goto", "guide_cancel"):
            send({"type": "guide_step", "id": req["id"], "guide": req["guide"],
                  "step": req.get("step", 1), "total": 3, "done": kind == "guide_cancel",
                  "request": req})
            continue
        if kind in VOICE:
            if kind == "listen_stop" and mode == "slow_voice":
                time.sleep(0.3)
            for reply in VOICE[kind](req):
                reply["request"] = req
                send(reply)
            continue
        if mode == "echo" or mode == "old":
            answer(req)
        elif mode == "reverse":
            held.append(req)
            if len(held) == 2:
                answer(held[1])
                answer(held[0])
                held = []
        elif mode == "exit_on_ask":
            sys.exit(3)
        elif mode == "bad_json":
            sys.stdout.write("this is not json\n")
            sys.stdout.flush()
        elif mode == "delayed":
            time.sleep(0.3)
            answer(req)
        elif mode == "silent":
            pass
        elif mode == "stream":
            for text in ("Press ", "Tab. ", "Then E."):
                delta(req, text)
            answer(req)
        elif mode == "slow_stream":
            for _ in range(5):
                time.sleep(0.2)
                delta(req, "word ")
            answer(req)
        elif mode == "queued":
            send({"type": "queued", "id": req["id"], "session": "s1", "position": 1})
            time.sleep(0.6)
            delta(req, "Done.")
            answer(req)


if __name__ == "__main__":
    main()
