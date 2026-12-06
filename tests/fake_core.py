"""A fake Rust core for the CoreClient tests: JSON lines on stdin/stdout.

Usage: fake_core.py <mode>
  echo         pong protocol 2; each request answered at once
  reverse      pong; asks answered in pairs, the second one first
  exit_on_ask  pong; exit code 3 on the first ask
  old          pong with protocol 1 (a PoC core)
  bad_json     pong; a bad line for each ask, no answer
  silent       pong; never answers an ask
  delayed      pong; each ask answered after 0.3 s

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


def main():
    mode = sys.argv[1]
    held = []
    for line in sys.stdin:
        req = json.loads(line)
        kind = req["type"]
        if kind == "ping":
            send({"type": "pong", "id": req.get("id"), "version": "0.2.0",
                  "protocol": 1 if mode == "old" else 2, "min_protocol": 1})
            continue
        if kind == "reset":
            send({"type": "reset_done", "id": req.get("id"), "request": req})
            continue
        if kind in ("progress", "guide_goto", "guide_cancel"):
            send({"type": "guide_step", "id": req["id"], "guide": req["guide"],
                  "step": req.get("step", 1), "total": 3, "done": kind == "guide_cancel",
                  "request": req})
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


if __name__ == "__main__":
    main()
