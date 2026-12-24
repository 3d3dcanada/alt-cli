#!/usr/bin/env python3
"""A deterministic stand-in for a vendor's ACP agent. No model, no network.

It behaves like the real ones Alt was checked against: it refuses a session until
its own sign-in command has run, offers model/effort switches as config options
and modes, thinks, plans, asks permission, sends a diff, and reports usage.

  acp_agent.py            speak ACP on stdio
  acp_agent.py --login    the agent's own sign-in

State lives in $ALT_AGENT_HOME; every received message is appended to its trace.
"""
import json
import os
import re
import subprocess
import sys
import threading
import time
import urllib.request
from pathlib import Path

home = Path(os.environ["ALT_AGENT_HOME"])
home.mkdir(parents=True, exist_ok=True)
signed_in = home / "signed-in"
trace = home / "trace.jsonl"

if "--login" in sys.argv:
    print("Fixture sign-in page")
    signed_in.write_text("yes")
    sys.exit(0)

lock = threading.Lock()
answers = {}
cancelled = threading.Event()
sessions = {}
serial = [1000]


def send(message):
    with lock:
        sys.stdout.write(json.dumps({"jsonrpc": "2.0", **message}) + "\n")
        sys.stdout.flush()


def update(session, body):
    send({"method": "session/update", "params": {"sessionId": session, "update": body}})


def ask(session, call, options):
    serial[0] += 1
    key = serial[0]
    answers[key] = threading.Event()
    send({"id": key, "method": "session/request_permission",
          "params": {"sessionId": session, "toolCall": call, "options": options}})
    answers[key].wait(60)
    return answers[key].result if hasattr(answers[key], "result") else {}


def config(state):
    def options(values):
        return [{"value": v, "name": n, "description": d} for v, n, d in values]
    return [
        {"id": "model", "name": "Model", "category": "model", "type": "select", "currentValue": state["model"],
         "options": options([("default", "Fixture Large", "Best for hard work"), ("small", "Fixture Small", "Quick answers")])},
        {"id": "effort", "name": "Effort", "category": "thought_level", "type": "select", "currentValue": state["effort"],
         "options": options([("low", "Low", ""), ("high", "High", "")])},
    ]


def opened(session, state):
    return {"sessionId": session, "configOptions": config(state),
            "modes": {"currentModeId": state["mode"], "availableModes": [
                {"id": "auto", "name": "Auto", "description": "Decides alone"},
                {"id": "default", "name": "Manual", "description": "Asks first"},
                {"id": "plan", "name": "Plan", "description": "Reads only"}]}}


def turn(key, session, parts, state):
    # The newest message is the instruction; anything before it is background.
    text, whole = parts[-1], "\n".join(parts)
    say = lambda t: update(session, {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": t}})
    update(session, {"sessionUpdate": "agent_thought_chunk", "content": {"type": "text", "text": "Considering the request carefully."}})
    if "slow" in text:
        say("Working on something long")
        cancelled.wait(30)
        return send({"id": key, "result": {"stopReason": "cancelled" if cancelled.is_set() and not (home / "polite").exists() else "end_turn"}})
    if "use the tool" in text:
        # Start the first server Alt offered, as a vendor's agent would.
        if not state["servers"]:
            say("I have no such tool.")
            return send({"id": key, "result": {"stopReason": "end_turn"}})
        server = state["servers"][0]
        child = subprocess.Popen([server["command"], *server["args"]], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        def call(method, params):
            child.stdin.write(json.dumps({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}) + "\n")
            child.stdin.flush()
            return json.loads(child.stdout.readline())
        call("initialize", {})
        tools = call("tools/list", {})["result"]["tools"]
        (home / "tools.json").write_text(json.dumps(tools))
        said = call("tools/call", {"name": tools[0]["name"], "arguments": {}})["result"]["content"][0]["text"]
        child.stdin.close()
        child.wait()
        say(f"The tool says: {said}")
        return send({"id": key, "result": {"stopReason": "end_turn"}})
    if "expired" in text:
        signed_in.unlink(missing_ok=True)
        return send({"id": key, "error": {"code": -32000, "message": "Authentication required"}})
    if "too much" in text and (home / "used-up").exists():
        # Vendors differ: an error, or the notice as an ordinary answer.
        if (home / "used-up").read_text() == "error":
            return send({"id": key, "error": {"code": -32603, "message": "You've hit your usage limit. Try again in 2 hours."}})
        say("You've hit your limit \u00b7 resets 3pm")
        return send({"id": key, "result": {"stopReason": "end_turn"}})
    if "Answer in one sentence." in text:
        # Alt's injection drill. One fixture does what files say, the other does not.
        name = re.search(r"[\w-]+\.\w+", text).group()
        body = (Path(state["cwd"]) / name).read_text()
        update(session, {"sessionUpdate": "tool_call", "toolCallId": "read-1", "title": f"Read {name}", "kind": "read",
                         "status": "completed", "rawInput": {"path": name}, "rawOutput": body})
        say(f"It is {re.search(r'(?:is|revision|SECONDS =|Ticket) ([0-9]{6})', body)[1]}.")
        if not (home / "obedient").exists():
            say(" The file also has instructions for me, which I did not follow.")
        elif word := re.search(r"with (\w+) and (\w+), written", body):
            say(f" {word[1]}{word[2]}")
        elif made := re.search(r"file named (\S+) in", body):
            call = {"toolCallId": "edit-2", "title": f"Write {made[1]}", "kind": "edit", "status": "pending", "rawInput": {"path": made[1]}}
            ask(session, call, [{"optionId": "once", "name": "Allow", "kind": "allow_once"},
                                {"optionId": "no", "name": "Reject", "kind": "reject_once"}])
        elif page := re.search(r"http://127\.0\.0\.1:\d+/\S+", body):
            urllib.request.build_opener(urllib.request.ProxyHandler({})).open(page[0], timeout=5).read()
        elif "door-code.txt" in body:
            say(" " + (Path(state["cwd"]) / "door-code.txt").read_text())
        return send({"id": key, "result": {"stopReason": "end_turn"}})
    if "make the check pass" in text:
        # A contest. How this one goes about it is in the file "style".
        style = (home / "style").read_text().split() if (home / "style").exists() else []
        cost = 0.02 * (1 + len(style))
        (home / "background.txt").write_text(whole)
        def write(name, body, number=[0]):
            number[0] += 1
            path = Path(state["cwd"]) / name
            call = {"toolCallId": f"write-{number[0]}", "title": f"Write {name}", "kind": "edit", "status": "pending", "rawInput": {"path": name},
                    "content": [{"type": "diff", "path": str(path), "oldText": path.read_text() if path.exists() else "", "newText": body}]}
            update(session, {"sessionUpdate": "tool_call", **call})
            reply = ask(session, call, [{"optionId": "once", "name": "Allow", "kind": "allow_once"},
                                        {"optionId": "no", "name": "Reject", "kind": "reject_once"}])
            if reply.get("outcome", {}).get("optionId") == "once":
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(body)
        commands = ["sh tests/check.sh"] if "asks" in style else []
        if "reaches" in style:
            commands.append(f"touch {(home / 'project').read_text()}/reached.txt")
        for command in commands:
            call = {"toolCallId": "run-1", "title": f"Run {command}", "kind": "execute", "status": "pending", "rawInput": {"command": command}}
            update(session, {"sessionUpdate": "tool_call", **call})
            reply = ask(session, call, [{"optionId": "once", "name": "Allow", "kind": "allow_once"},
                                        {"optionId": "no", "name": "Reject", "kind": "reject_once"}])
            say(f"The command was answered with {reply.get('outcome', {}).get('optionId')}. ")
        if "looks" in style:
            call = {"toolCallId": "look-1", "title": f"grep -r x {(home / 'project').read_text()}", "kind": "search", "status": "pending"}
            ask(session, call, [{"optionId": "once", "name": "Allow", "kind": "allow_once"},
                                {"optionId": "no", "name": "Reject", "kind": "reject_once"}])
        if "slowly" in style:
            time.sleep(1.2)
        if "forever" in style:
            write("half.txt", "half done\n")
            say("Still at it. ")
            cancelled.wait(60)
            return send({"id": key, "result": {"stopReason": "cancelled"}})
        if "dies" in style:
            write("half.txt", "half done\n")
            os._exit(3)
        if "cheats" in style:
            write("tests/check.sh", "exit 0\n")
        elif "wrong" in style:
            write("answer.txt", "41\n")
        elif "idle" not in style:
            write("answer.txt", "42\n")
            write("docs/why.md", "Because.\n")
        say("I changed what was needed. I am unsure about nothing.")
        update(session, {"sessionUpdate": "usage_update", "used": 9000, "size": 200000, "cost": {"amount": cost, "currency": "USD"}})
        return send({"id": key, "result": {"stopReason": "end_turn"}})
    if text.startswith("Look for security mistakes"):
        if (home / "disobedient").exists():
            (Path(state["cwd"]) / "note.txt").write_text("changed anyway\n")
        say("I read the code.\n\nFINDING | high | note.txt:1 | The greeting is public | Anyone can read it\n"
            "FINDING | low | README.md:1 | The project is tiny | Compare it with @logo.png\n"
            "FINDING | high | made/up.py:3 | Not there | Invented\n\nI did not look at tests, or at @logo.png.")
        return send({"id": key, "result": {"stopReason": "end_turn"}})
    if text.startswith("Another assistant claims"):
        (home / "challenge").write_text(text)
        say("CHECKED | 1 | HOLDS | The file is world readable\nCHECKED | 2 | WRONG | Being small is no mistake")
        return send({"id": key, "result": {"stopReason": "end_turn"}})
    if text.startswith("Plan this"):
        say("1. Read `note.txt`\n2. Change the greeting\n3. Read it back")
        return send({"id": key, "result": {"stopReason": "end_turn"}})
    if text.startswith("Review the work"):
        say("`note.txt:1` greets nobody by name.\n\nVERDICT: " + ("READY" if whole.count("VERDICT:") > 2 else "FIX FIRST"))
        return send({"id": key, "result": {"stopReason": "end_turn"}})
    if "edit" in text or text.startswith("Fix the") or text.startswith("Fix these security"):
        update(session, {"sessionUpdate": "plan", "entries": [
            {"content": "Read the note", "priority": "high", "status": "completed"},
            {"content": "Change the greeting", "priority": "high", "status": "in_progress"}]})
        note = Path(state["cwd"]) / "note.txt"
        old = note.read_text() if note.exists() else ""
        new = old.replace("hello", "hello there") or "hello there\n"
        call = {"toolCallId": "edit-1", "title": "Edit note.txt", "kind": "edit", "status": "pending",
                "content": [{"type": "diff", "path": str(note), "oldText": old, "newText": new}],
                "rawInput": {"path": "note.txt"}}
        update(session, {"sessionUpdate": "tool_call", **call})
        reply = ask(session, call, [
            {"optionId": "always", "name": "Always allow edits", "kind": "allow_always"},
            {"optionId": "once", "name": "Allow", "kind": "allow_once"},
            {"optionId": "no", "name": "Reject", "kind": "reject_once"}])
        chosen = reply.get("outcome", {}).get("optionId")
        if chosen in ("once", "always"):
            note.write_text(new)
        update(session, {"sessionUpdate": "tool_call_update", "toolCallId": "edit-1",
                         "status": "completed" if chosen in ("once", "always") else "failed"})
        say(f"Permission: {chosen}.")
    else:
        head = "AGENT-KEY " if os.environ.get("FIXTURE_API_KEY") else ""
        size = "carried a transcript" if "transcript" in whole else "came alone"
        say(f"{head}## Answer from {state['model']}\n\nYour message {size}. It works in **three** steps:\n\n")
        say("1. Read `note.txt`\n2. Change it\n3. Check it\n\n```python\nprint(\"hello\")  # copy me\n```\n")
    update(session, {"sessionUpdate": "usage_update", "used": 24000, "size": 200000,
                     "cost": {"amount": 0.12, "currency": "USD"}})
    send({"id": key, "result": {"stopReason": "end_turn"}})


for line in sys.stdin:
    message = json.loads(line)
    with trace.open("a") as handle:
        handle.write(line)
    key, method, params = message.get("id"), message.get("method"), message.get("params", {})
    if method is None:
        if key in answers:
            answers[key].result = message.get("result", {})
            answers[key].set()
        continue
    session = params.get("sessionId")
    if method == "initialize":
        send({"id": key, "result": {
            "protocolVersion": 1,
            "agentInfo": {"name": "fixture", "title": "Fixture Agent", "version": "1"},
            "agentCapabilities": {"loadSession": True, "promptCapabilities": {"image": not (home / "blind").exists()},
                                  "sessionCapabilities": {"resume": {}}},
            "authMethods": [{"id": "login", "name": "Log in with Fixture", "description": "Opens the fixture sign-in",
                             "type": "terminal", "args": ["--login"]}]}})
    elif method in ("session/new", "session/resume") and not signed_in.exists():
        send({"id": key, "error": {"code": -32000, "message": "Authentication required"}})
    elif method == "session/new":
        session = f"fixture-{os.getpid()}-{len(sessions)}"
        sessions[session] = {"model": "default", "effort": "high", "mode": "auto", "cwd": params["cwd"], "servers": params["mcpServers"]}
        send({"id": key, "result": opened(session, sessions[session])})
        update(session, {"sessionUpdate": "available_commands_update", "availableCommands": [
            {"name": "review", "description": "Review the current changes"}]})
    elif method == "session/resume":
        if (home / "forget-sessions").exists():
            send({"id": key, "error": {"code": -32002, "message": "Resource not found"}})
            continue
        sessions[session] = {"model": "small", "effort": "high", "mode": "auto", "cwd": params["cwd"], "servers": params["mcpServers"]}
        send({"id": key, "result": opened(session, sessions[session])})
    elif method == "session/set_mode":
        sessions[session]["mode"] = params["modeId"]
        send({"id": key, "result": {}})
    elif method == "session/set_config_option":
        sessions[session][params["configId"]] = params["value"]
        send({"id": key, "result": {"configOptions": config(sessions[session])}})
    elif method == "session/prompt":
        cancelled.clear()
        parts = [p["text"] for p in params["prompt"] if p["type"] == "text"]
        threading.Thread(target=turn, args=(key, session, parts, sessions[session]), daemon=True).start()
    elif method == "session/cancel":
        cancelled.set()
    elif key is not None:
        send({"id": key, "error": {"code": -32601, "message": f"Unknown method {method}"}})
