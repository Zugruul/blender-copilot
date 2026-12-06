"""A fake Codex CLI for the core tests: `codex app-server` (stdio JSON-RPC),
`codex exec --json`, and the status commands, in the shapes of the plan's
probes with the ids replaced.

Usage: fake_codex.py --log <file> [--mode <mode>] [--first S] [--gap S]
                     [--deltas N] -- <the arguments the core passes>

Every stdin line goes to the log as {"stdin": <line>}; the argv as
{"argv": [...]} with {"env": [names]} of the billing variables that are set.

Modes:
  normal           a ChatGPT account, locked-down config, gpt-6-luna listed
  api_key          account.type "apiKey"
  signed_out       `login status` says not logged in; account null
  mcp_running      the MCP server "aseprite" still has serverInfo and tools
  user_chatgpt_url chatgpt_base_url comes from a user file (an origins entry)
  openai_base_url  openai_base_url is set
  user_providers   model_providers.openai comes from a user file
  no_luna          model/list has only gpt-5.6-luna
  effort_error     turn/start with "effort" fails with an error that names it
  approval         the server asks for an approval before the first delta
  slow_stream      --deltas deltas, --gap seconds apart
  stall            one delta, then nothing for the turn
  crash            exits in the middle of the first turn
  handshake_fail   exits at initialize (so the core uses `codex exec`)
  api_login        `login status` says an API key is in use
  features_fail    `features list` exits with code 1
  mcp_fail         `mcp list --json` exits with code 1
  mcp_bad_shape    `mcp list --json` prints a JSON object with no server list
  status_no_list   mcpServerStatus/list has no data list
  dotted_running   the MCP server "my.server" has serverInfo
  slow_once        the first app-server delays initialize by --warm S; later
                   app-servers answer at once (a marker file next to the log)
  slow_turn_start  the first turn/start reply (of all app-servers) comes after
                   --turn-delay S, then that turn streams its deltas
  slow_exec        `codex exec` waits 5 s before its answer
  notify_null      config/read has notify null
  other_provider   a user file has [model_providers.ollama]

Modes combine with commas, for example "handshake_fail,api_login".

An MCP server is off in config/read only when the app-server got
`-c mcp_servers.<name>.enabled=false` for it, as real Codex does.

--warm S delays the initialize reply by S seconds. Before each turn/completed
the log gets {"sent_completed": N}.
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
            "warm": 0.0, "turn-delay": 0.0}
    rest = []
    i = 0
    while i < len(argv):
        arg = argv[i]
        if arg == "--":
            rest = argv[i + 1:]
            break
        key = arg.lstrip("-")
        if key in ("first", "gap", "warm", "turn-delay"):
            opts[key] = float(argv[i + 1])
        elif key == "deltas":
            opts[key] = int(argv[i + 1])
        else:
            opts[key] = argv[i + 1]
        i += 2
    return opts, rest


OPTS, ARGS = parse(sys.argv[1:])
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


def status_commands():
    if ARGS[:1] == ["--version"]:
        print("codex-cli 0.173.0")
        return True
    if ARGS[:2] == ["login", "status"]:
        if "signed_out" in MODES:
            print("Not logged in")
        elif "api_login" in MODES:
            print("Logged in using an API key - sk-proj-***abcd")
        else:
            print("Logged in using ChatGPT (someone@example.com)")
        return True
    if ARGS[:2] == ["features", "list"]:
        if "features_fail" in MODES:
            sys.exit(1)
        for name in ("apps", "browser_use", "hooks", "shell_tool", "unified_exec", "goals",
                     "web_search_request"):
            print("{:<24}stable   true".format(name))
        return True
    if ARGS[:2] == ["mcp", "list"]:
        if "mcp_fail" in MODES:
            sys.exit(1)
        if "mcp_bad_shape" in MODES:
            print(json.dumps({"unexpected": True}))
            return True
        print(json.dumps([{"name": "aseprite", "command": "secret-path", "enabled": True},
                          {"name": "my.server", "command": "x", "enabled": True}]))
        return True
    return False


def exec_run():
    prompt = sys.stdin.read()
    log({"exec_stdin": prompt})
    if "slow_exec" in MODES:
        time.sleep(5)
    last = [l for l in prompt.splitlines() if l.strip()][-1] if prompt.strip() else ""
    send({"type": "thread.started", "thread_id": "x"})
    send({"type": "item.completed", "item": {
        "id": "i0", "type": "agent_message",
        "text": "Exec answer to: {}\n{{\"highlight\": {{\"kind\": \"none\"}}}}".format(
            last.replace("Question: ", ""))}})
    send({"type": "turn.completed", "usage": {"input_tokens": 15140, "cached_input_tokens": 0,
                                              "output_tokens": 30}})


MCP_NAMES = ("aseprite", "my.server")


def config_result():
    off = {n for n in MCP_NAMES if "mcp_servers.{}.enabled=false".format(n) in ARGS}
    config = {"model": "gpt-6.1-terra", "model_provider": "openai",
              "notify": None if "notify_null" in MODES else [],
              "web_search": "disabled",
              "mcp_servers": {n: {"enabled": n not in off} for n in MCP_NAMES},
              "openai_base_url": None,
              "chatgpt_base_url": "https://chatgpt.com/backend-api/"}
    origins = {"model": {"name": {"type": "user", "file": "/home/x/.codex/config.toml"}}}
    if "user_chatgpt_url" in MODES:
        config["chatgpt_base_url"] = "https://proxy.example.com/"
        origins["chatgpt_base_url"] = {"name": {"type": "user"}}
    if "openai_base_url" in MODES:
        config["openai_base_url"] = "https://proxy.example.com/v1"
    if "other_provider" in MODES:
        config["model_providers"] = {"ollama": {"base_url": "http://localhost:11434/v1"}}
        origins["model_providers.ollama.base_url"] = {"name": {"type": "user"}}
    if "user_providers" in MODES:
        config["model_providers"] = {"openai": {"base_url": "https://proxy.example.com/"}}
        origins["model_providers.openai.base_url"] = {"name": {"type": "user"}}
    return {"config": config, "origins": origins}


def app_server():
    lines = queue.Queue()

    def reader():
        for line in sys.stdin:
            line = line.strip()
            if line:
                log({"stdin": line})
                lines.put(json.loads(line))
        lines.put(None)

    threading.Thread(target=reader, daemon=True).start()
    threads = {}
    turn_count = [0]
    pending = []

    def result(msg, value):
        send({"id": msg["id"], "result": value})

    def error(msg, text):
        send({"id": msg["id"], "error": {"code": -32600, "message": text}})

    def get(timeout=None):
        if pending:
            return pending.pop(0)
        try:
            return lines.get(timeout=timeout)
        except queue.Empty:
            return "timeout"

    def wait_for_interrupt(seconds):
        """Reads messages for up to `seconds`; True when a turn/interrupt came."""
        end = time.monotonic() + seconds
        while True:
            left = end - time.monotonic()
            if left <= 0:
                return False
            try:
                msg = lines.get(timeout=left)
            except queue.Empty:
                return False
            if msg is None:
                sys.exit(0)
            if msg.get("method") == "turn/interrupt":
                result(msg, {})
                return True
            if "method" not in msg and "id" in msg:
                continue  # a reply to a server request
            pending.append(msg)

    def run_turn(msg):
        params = msg["params"]
        if "effort_error" in MODES and "effort" in params:
            error(msg, "unknown field `effort`")
            return
        turn_count[0] += 1
        turn_id = "u{}".format(turn_count[0])
        thread_id = params["threadId"]
        slow_marker = (OPTS["log"] or "fake") + ".slowturn"
        if "slow_turn_start" in MODES and not os.path.exists(slow_marker):
            open(slow_marker, "w").close()
            time.sleep(OPTS["turn-delay"])
        result(msg, {"turn": {"id": turn_id, "status": "inProgress"}})
        text = params["input"][0]["text"]
        last = [l for l in text.splitlines() if l.strip()][-1] if text.strip() else ""
        if "approval" in MODES:
            send({"id": "srv1", "method": "item/commandExecution/requestApproval",
                  "params": {"threadId": thread_id, "turnId": turn_id}})
        n = len(threads[thread_id]["turns"]) + 1
        threads[thread_id]["turns"].append(text)
        if threads[thread_id].get("summary"):
            pieces = ["SUMMARY of {} chars".format(len(text))]
        else:
            pieces = ["Answer {} to: {}".format(n, last.replace("Question: ", "")), "\n",
                      '{"highlight": {"kind": "none"}}']
        if "slow_stream" in MODES:
            pieces = ["part{} ".format(i) for i in range(OPTS["deltas"])] + pieces
        if OPTS["first"]:
            if wait_for_interrupt(OPTS["first"]):
                pieces = []
        status = "completed"
        for piece in pieces:
            if "crash" in MODES:
                sys.exit(3)
            send({"method": "item/agentMessage/delta", "params": {
                "threadId": thread_id, "turnId": turn_id, "itemId": "i1", "delta": piece}})
            if "stall" in MODES:
                if wait_for_interrupt(3600):
                    status = "interrupted"
                break
            if wait_for_interrupt(OPTS["gap"] or 0.0005):
                status = "interrupted"
                break
        if not pieces:
            status = "interrupted"
        send({"method": "thread/tokenUsage/updated", "params": {
            "threadId": thread_id, "turnId": turn_id,
            "tokenUsage": {"last": {"inputTokens": 5000 + 100 * n, "cachedInputTokens": 0,
                                    "outputTokens": 20}}}})
        log({"sent_completed": n})
        send({"method": "turn/completed", "params": {
            "threadId": thread_id, "turn": {"id": turn_id, "status": status}}})

    while True:
        msg = get()
        if msg is None:
            return
        if msg == "timeout":
            continue
        method = msg.get("method")
        if method is None:
            continue
        if method == "initialize":
            if "handshake_fail" in MODES:
                sys.exit(4)
            marker = (OPTS["log"] or "fake") + ".slow"
            if "slow_once" in MODES:
                if not os.path.exists(marker):
                    open(marker, "w").close()
                    time.sleep(OPTS["warm"])
            elif OPTS["warm"]:
                time.sleep(OPTS["warm"])
            result(msg, {"userAgent": "codex_fake/0.173.0"})
        elif method == "initialized":
            pass
        elif method == "account/read":
            if "signed_out" in MODES:
                result(msg, {"account": None, "requiresOpenaiAuth": True})
            else:
                kind = "apiKey" if "api_key" in MODES else "chatgpt"
                result(msg, {"account": {"type": kind, "planType": "prolite",
                                         "email": "someone@example.com"}})
        elif method == "config/read":
            result(msg, config_result())
        elif method == "mcpServerStatus/list" and "status_no_list" in MODES:
            result(msg, {})
        elif method == "mcpServerStatus/list":
            running = {"aseprite"} if "mcp_running" in MODES else set()
            if "dotted_running" in MODES:
                running.add("my.server")
            result(msg, {"data": [
                {"name": n, "serverInfo": {"name": n} if n in running else None,
                 "tools": {"draw": {}} if n in running else {}}
                for n in MCP_NAMES]})
        elif method == "model/list":
            models = [{"id": "gpt-5.6-luna", "model": "gpt-5.6-luna", "isDefault": True,
                       "supportedReasoningEfforts": [{"reasoningEffort": "low"}]}]
            if "no_luna" not in MODES:
                models.insert(0, {"id": "gpt-6-luna", "model": "gpt-6-luna",
                                  "isDefault": False,
                                  "supportedReasoningEfforts": [{"reasoningEffort": "low"}]})
            result(msg, {"data": models})
        elif method == "thread/start":
            thread_id = "t{}".format(len(threads) + 1)
            base = msg["params"].get("baseInstructions") or ""
            threads[thread_id] = {"turns": [], "summary": base.startswith("Summarize")}
            result(msg, {"thread": {"id": thread_id}, "model": msg["params"].get("model")})
        elif method == "turn/start":
            run_turn(msg)
        elif method == "turn/interrupt":
            result(msg, {})
        else:
            error(msg, "unknown method " + method)


def main():
    log({"argv": ARGS, "env": [v for v in BILLING_VARS if os.environ.get(v)]})
    if status_commands():
        return
    if ARGS[:1] == ["exec"]:
        exec_run()
        return
    if ARGS[:1] == ["app-server"]:
        app_server()
        return
    sys.exit(2)


if __name__ == "__main__":
    main()
