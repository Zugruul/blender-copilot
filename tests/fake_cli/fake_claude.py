"""A fake Claude Code CLI for the core tests: the stream-json formats of
`claude -p --input-format stream-json --output-format stream-json`, recorded
from the probes of the plan with the ids replaced.

Usage: fake_claude.py --log <file> [--mode <mode>] [--first S] [--gap S]
                      [--deltas N] -- <the arguments the core passes>

The options before "--" come from the test's wrapper script; the core's own
arguments come after it. Every line the fake gets on stdin goes to the log
file as {"stdin": <line>}, and the argv as {"argv": [...]} at start, with
{"env": [names]} of the billing variables that are set.

Modes:
  normal        answers each turn with "Answer N to: <last question line>"
  slow_start    sleeps --first seconds before the first delta of each turn
  slow_stream   --deltas deltas, --gap seconds apart
  stall         one delta, then no more output for the turn
  error_result  a result with is_error true
  crash         exits with code 3 in the middle of the first turn
  api_key       system/init has apiKeySource "ANTHROPIC_API_KEY"
  tools         system/init has a tool, so the session is not locked down
  signed_out    `auth status --json` says loggedIn false
  no_exit       a summary run never ends
  crash_second  the first process exits with code 3 in its second turn
  no_init       a turn has no system/init line before its result
  summary_api_key  a summary run's init line has apiKeySource "ANTHROPIC_API_KEY"
  auth_hang     `auth status --json` never ends

Modes combine with commas. --mode-file F reads the modes from the file F at
each start, when it exists (a test can sign the fake in or out).

A summary run is a run without --input-format: one input on stdin, then the
init line and the result as stream-json.

--summary-delay S makes a summary run wait S seconds. --auth-delay S makes
`auth status` wait S seconds before it answers. Before each result the
log gets {"sent_result": N}.
"""

import json
import os
import queue
import sys
import threading
import time

BILLING_VARS = ("ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN", "ANTHROPIC_BASE_URL",
                "CLAUDE_CODE_USE_BEDROCK", "CLAUDE_CODE_USE_VERTEX", "CLAUDE_CODE_USE_FOUNDRY",
                "OPENAI_API_KEY", "CODEX_API_KEY", "OPENAI_BASE_URL")


def parse(argv):
    opts = {"log": None, "mode": "normal", "first": 0.0, "gap": 0.0, "deltas": 3,
            "summary-delay": 0.0, "auth-delay": 0.0}
    rest = []
    i = 0
    while i < len(argv):
        arg = argv[i]
        if arg == "--":
            rest = argv[i + 1:]
            break
        key = arg.lstrip("-")
        if key in ("first", "gap", "summary-delay", "auth-delay"):
            opts[key] = float(argv[i + 1])
        elif key == "deltas":
            opts[key] = int(argv[i + 1])
        else:
            opts[key] = argv[i + 1]
        i += 2
    return opts, rest


OPTS, ARGS = parse(sys.argv[1:])
if OPTS.get("mode-file") and os.path.exists(OPTS["mode-file"]):
    with open(OPTS["mode-file"], encoding="utf-8") as _f:
        OPTS["mode"] = _f.read().strip() or "normal"
MODES = set(OPTS["mode"].split(","))
LOCK = threading.Lock()


def log(obj):
    if OPTS["log"]:
        with LOCK, open(OPTS["log"], "a", encoding="utf-8") as handle:
            handle.write(json.dumps(obj) + "\n")


def send(obj):
    with LOCK:
        sys.stdout.write(json.dumps(obj) + "\n")
        sys.stdout.flush()


def flag_value(name):
    if name in ARGS:
        index = ARGS.index(name)
        if index + 1 < len(ARGS):
            return ARGS[index + 1]
    return None


def status_commands():
    if ARGS[:1] == ["--version"]:
        print("2.1.337 (Claude Code)")
        return True
    if ARGS[:2] == ["auth", "status"]:
        if "auth_hang" in MODES:
            time.sleep(60)
        if OPTS["auth-delay"]:
            time.sleep(OPTS["auth-delay"])
        signed_in = "signed_out" not in MODES
        print(json.dumps({"loggedIn": signed_in, "authMethod": "claude.ai" if signed_in else None,
                          "apiProvider": "firstParty", "subscriptionType": "max",
                          "email": "someone@example.com"}))
        return True
    return False


def summary_run():
    """`claude -p --output-format stream-json`: one input on stdin, then the
    init line and one result."""
    text = sys.stdin.read()
    log({"summary_stdin": text, "system_file": flag_value("--system-prompt-file")})
    if "no_exit" in MODES:
        time.sleep(60)
    if OPTS["summary-delay"]:
        time.sleep(OPTS["summary-delay"])
    if "stream-json" in ARGS:
        send({"type": "system", "subtype": "init", "session_id": "s-sum", "tools": [],
              "mcp_servers": [], "permissionMode": "dontAsk",
              "apiKeySource": "ANTHROPIC_API_KEY" if "summary_api_key" in MODES else "none"})
    send({"type": "result", "subtype": "success", "is_error": False,
          "result": "SUMMARY of {} chars".format(len(text)),
          "usage": {"input_tokens": 50, "output_tokens": 10}, "total_cost_usd": 0.001})


def main():
    log({"argv": ARGS, "env": [v for v in BILLING_VARS if os.environ.get(v)],
         "cwd_files": sorted(os.listdir("."))})
    if status_commands():
        return
    if "--input-format" not in ARGS:
        summary_run()
        return
    lines = queue.Queue()

    def reader():
        for line in sys.stdin:
            line = line.strip()
            if line:
                log({"stdin": line})
                lines.put(json.loads(line))
        lines.put(None)

    threading.Thread(target=reader, daemon=True).start()
    turn = 0
    total_cost = 0.0
    interrupted = threading.Event()
    pending = []

    def next_message(timeout=None):
        if pending:
            return pending.pop(0)
        try:
            return lines.get(timeout=timeout)
        except queue.Empty:
            return "timeout"

    def drain_controls(wait):
        """Reads control requests that came during a turn; keeps user lines."""
        end = time.monotonic() + wait
        while True:
            left = end - time.monotonic()
            try:
                msg = lines.get(timeout=max(left, 0.001))
            except queue.Empty:
                return
            if msg is None:
                sys.exit(0)
            if msg.get("type") == "control_request":
                send({"type": "control_response", "response": {
                    "subtype": "success", "request_id": msg.get("request_id")}})
                interrupted.set()
                return
            pending.append(msg)
            if left <= 0:
                return

    while True:
        msg = next_message()
        if msg is None:
            return
        if msg == "timeout" or msg.get("type") != "user":
            continue
        turn += 1
        interrupted.clear()
        content = msg["message"]["content"]
        last = [l for l in content.splitlines() if l.strip()][-1] if content.strip() else ""
        if "no_init" not in MODES:
          send({"type": "system", "subtype": "init", "session_id": "s-fake",
              "model": "claude-haiku-5-5",
              "tools": ["Bash"] if "tools" in MODES else [],
              "mcp_servers": [], "slash_commands": [],
              "apiKeySource": "ANTHROPIC_API_KEY" if "api_key" in MODES else "none",
              "permissionMode": "dontAsk"})
        if "slow_start" in MODES and OPTS["first"]:
            drain_controls(OPTS["first"])
        answer = "Answer {} to: {}".format(turn, last.replace("Question: ", ""))
        words = [answer, "\n", '{"highlight": {"kind": "none"}}']
        if "slow_stream" in MODES:
            words = ["part{} ".format(i) for i in range(OPTS["deltas"])] + words
        sent = []
        for index, piece in enumerate(words):
            if interrupted.is_set():
                break
            if "crash" in MODES:
                sys.exit(3)
            marker = (OPTS["log"] or "fake") + ".crashed"
            if "crash_second" in MODES and turn == 2 and not os.path.exists(marker):
                open(marker, "w").close()
                sys.exit(3)
            send({"type": "stream_event", "event": {
                "type": "content_block_delta", "index": 0,
                "delta": {"type": "text_delta", "text": piece}}})
            sent.append(piece)
            if "stall" in MODES:
                drain_controls(3600)
                break
            if OPTS["gap"]:
                drain_controls(OPTS["gap"])
            else:
                drain_controls(0)
        stopped = interrupted.is_set()
        total_cost += 0.002
        error = "error_result" in MODES
        log({"sent_result": turn})
        send({"type": "result", "subtype": "error_during_execution" if error else "success",
              "is_error": error, "result": "".join(sent),
              "usage": {"input_tokens": 600 + 10 * turn, "cache_read_input_tokens": 100,
                        "cache_creation_input_tokens": 5, "output_tokens": 20},
              "total_cost_usd": total_cost, "duration_ms": 500,
              "terminal_reason": "aborted_streaming" if stopped else "completed"})


if __name__ == "__main__":
    main()
