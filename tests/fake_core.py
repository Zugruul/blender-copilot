"""A fake Rust core for the CoreClient tests: JSON lines on stdin/stdout.

Usage: fake_core.py <mode>
  echo         pong protocol 1; each ask answered at once
  reverse      pong; asks answered in pairs, the second one first
  exit_on_ask  pong; exit code 3 on the first ask
  old          pong with protocol 0
  bad_json     pong; a bad line for each ask, no answer
  silent       pong; never answers an ask
"""

import json
import sys


def send(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()


def answer(req):
    send({"v": 1, "id": req["id"], "type": "answer", "source": "router",
          "text": "answer to " + req["question"],
          "highlight": {"kind": "key", "keys": ["E"]},
          "usage": {"latency_ms": 0.1, "input_tokens": 0, "output_tokens": 0,
                    "cached_input_tokens": 0, "reasoning_tokens": 0, "cost_usd": 0.0}})


def main():
    mode = sys.argv[1]
    held = []
    for line in sys.stdin:
        req = json.loads(line)
        if req["type"] == "ping":
            send({"type": "pong", "id": req.get("id"), "version": "0.1.0",
                  "protocol": 0 if mode == "old" else 1})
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
        elif mode == "silent":
            pass


if __name__ == "__main__":
    main()
