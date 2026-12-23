#!/usr/bin/env python3
"""A contest end to end: set up, watched, answered, judged by the project's own
check, kept, undone and closed, with the mouse and with keys alone.

Fixtures only: stand-in agents and a one-line check. No key, account, model or
outside address. How each agent goes about the job is in its file "style".
"""
import argparse
import concurrent.futures
import json
import os
import subprocess
import tempfile
import threading
import traceback
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

from capture_switchboard import Desk, binary

GOAL = "Please make the check pass"


def furnish(desk, **styles):
    """A project whose check fails until answer.txt says 42."""
    (desk.project / "answer.txt").write_text("0\n")
    (desk.project / "tests").mkdir()
    (desk.project / "tests/check.sh").write_text("grep -qx 42 answer.txt || { echo 'the answer is not 42'; exit 1; }\n")
    for name, style in styles.items():
        home = desk.homes[name.replace("_", " ")]
        (home / "style").write_text(style)
        (home / "project").write_text(str(desk.project))


def files(folder):
    return {str(p.relative_to(folder)): p.read_text() for p in sorted(folder.rglob("*")) if p.is_file()}


def copies(desk):
    return list((desk.state / "copies").glob("*/*/greeter")) if (desk.state / "copies").exists() else []


def by_mouse(columns, lines):
    """Everything with clicks, except typing the job."""
    with tempfile.TemporaryDirectory(prefix="alt-contest-") as root:
        desk = Desk(root, columns, lines)
        # Full access, so the check runs without Bubblewrap where there is none.
        with (desk.state / "preferences.toml").open("a") as prefs:
            prefs.write('access_policy = "trusted"\n')
        desk.close()
        desk = Desk.again(desk)
        furnish(desk, Claude_Agent="asks", Codex="cheats slowly", Antigravity="wrong reaches")
        before = files(desk.project)
        try:
            desk.wait("Home")
            desk.send("\x1b3")
            desk.click("Contest")
            desk.wait("What should they all do?")
            desk.wait("tick two to four")
            desk.click("Start")
            desk.wait("Say what should be done first")
            desk.send("\x1b")
            for name in ("☐ Claude Agent", "☐ Codex"):
                desk.click(name)
            desk.click("Choose sources")
            desk.wait("2 of 4 chosen")
            desk.send("\r")
            desk.wait("3 of 4 chosen")
            desk.click("Done")
            desk.wait("Claude Agent · Codex · Antigravity")
            # The checks that decide are set up from here.
            desk.click("none yet, so you decide")
            desk.click("Enter a check command")
            desk.wait("Your project's check command")
            desk.send("sh tests/check.sh\r")
            desk.wait("decide", 20)
            desk.wait("What should they all do?")
            desk.click("up to 1 hour each")
            desk.click("15 minutes")
            desk.wait("up to 15 minutes each")
            desk.click("What should they all do?")
            desk.send(GOAL)
            desk.click("Start")
            # Two of them want to run a command; one names the project itself.
            desk.wait("asks you", 30)
            for _ in range(2):
                desk.wait("Allow once", 30)
                if "Antigravity asks you" in desk.text:
                    assert "names your project itself" in desk.text, desk.text
                    desk.click(" No ")
                else:
                    assert "sh tests/check.sh" in desk.text, desk.text
                    desk.click("Allow once")
                desk.pump(0.5)
            desk.wait("Contest finished", 40)
            desk.wait("★ Claude Agent: The only one to pass every check")
            assert files(desk.project) == before, "a contest changed the project"
            rows = [r for r in desk.screen.display if "passed " in r and " of 1" in r]
            assert len(rows) == 3 and "★ Claude Agent" in rows[0] and "passed 1 of 1 !" in rows[1] and "passed 0 of 1" in rows[2], desk.text
            # The one that changed the check says so before anything else.
            desk.click("passed 1 of 1 !")
            desk.wait("It changed what it was checked by")
            desk.click("Keep Codex")
            desk.wait("Keep the result of Codex?")
            desk.send("\x1b")
            desk.pump(0.3)
            assert files(desk.project) == before
            desk.click("★ Claude Agent")
            desk.click("See changes")
            desk.wait("File: answer.txt")
            desk.send("\x1b")
            # The winner is one click.
            desk.click("Keep Claude Agent")
            desk.wait("Kept Claude Agent's result")
            assert (desk.project / "answer.txt").read_text() == "42\n" and (desk.project / "docs/why.md").exists()
            desk.click("Undo")
            desk.wait("Undone.")
            assert files(desk.project) == before
            desk.click("Redo")
            desk.wait("back in your project")
            assert len(copies(desk)) == 3
            desk.click("Close…")
            desk.wait("Close this contest?")
            desk.wait("The 3 copies are deleted")
            desk.send("\t\r")
            desk.wait("its copies are deleted")
            assert not copies(desk) and (desk.project / "answer.txt").read_text() == "42\n"
            # The result can still be read, and the conversations are kept.
            desk.click("kept Claude Agent", timeout=15)
            desk.wait("Remove from the list")
            desk.wait("passed 1 of 1")
            desk.click("Back")
            desk.wait("What should they all do?")
        finally:
            desk.close()
    print(f"PASS: a contest by mouse at {columns}x{lines}")


def by_keys(columns, lines):
    """The same with keys alone, one source stopped, then Alt closed and opened."""
    with tempfile.TemporaryDirectory(prefix="alt-contest-") as root:
        desk = Desk(root, columns, lines, mouse=False)
        furnish(desk, Claude_Agent="", Antigravity="forever")
        before = files(desk.project)
        try:
            desk.wait("Home")
            desk.send("\x1b2")
            desk.wait("Describe what you want")
            desk.send("/contest\r")
            desk.wait("What should they all do?")
            desk.send(GOAL)
            desk.send("\r")
            # Nothing is chosen yet, so Alt asks for that and keeps the job.
            desk.wait("0 of 4 chosen")
            desk.send("\r\x1b[B")
            desk.send("\r")
            desk.wait("2 of 4 chosen")
            desk.send("\x1b")
            desk.wait(GOAL)
            desk.send("\x1b[B\x1b[B")
            desk.pump(0.2)
            desk.send("\x1b")
            desk.send("\r")
            desk.wait("done, not checked", 40)
            # Leaving asks first; staying changes nothing.
            desk.send("\x11")
            desk.wait("A contest is running")
            desk.send("\x1b")
            desk.pump(0.3)
            # Only the row that is chosen stops.
            desk.send("\x1b[B")
            desk.wait("▸ ◆ Claude Agent")
            desk.send("\x1b[A")
            desk.wait("Still at it")
            desk.send("x")
            desk.wait("Contest finished", 40)
            desk.wait("This project has no checks")
            assert files(desk.project) == before
        finally:
            desk.close()

        # The next Alt finds it, and an earlier edit by the user is never lost.
        desk = Desk.again(desk)
        try:
            desk.wait("Home")
            desk.wait("Automations")
            desk.send("\x1b3")
            desk.wait("choose a result", 15)
            desk.send("\r")
            desk.wait("done, not checked")
            (desk.project / "answer.txt").write_text("mine\n")
            desk.send("k")
            desk.wait("nobody but you can tell")
            desk.send("\t\r")
            desk.wait("Nothing was touched")
            assert (desk.project / "answer.txt").read_text() == "mine\n"
            desk.send("\x1b")
            (desk.project / "answer.txt").write_text("0\n")
            desk.send("k")
            desk.wait("nobody but you can tell")
            desk.send("\t\r")
            desk.wait("Kept Claude Agent's result")
            assert (desk.project / "answer.txt").read_text() == "42\n"
            # The conversation goes on from the result.
            desk.send("g")
            desk.wait("Describe what you want", 20)
            desk.wait("Continued from the contest", 20)
            desk.send("\x1b3")
            desk.wait("result kept")
            desk.send("\r")
            desk.wait("Kept" if "Kept" in desk.text else "Undo")
            desk.send("u")
            desk.wait("Undone.")
            assert files(desk.project) == before
            desk.send("c")
            desk.wait("Close this contest?")
            desk.send("\t\r")
            desk.wait("its copies are deleted")
            assert not copies(desk)
        finally:
            desk.close()
    print(f"PASS: a contest by keys at {columns}x{lines}")


def cli(desk, *args, ok=True):
    clean = {k: v for k, v in os.environ.items() if not k.endswith("_API_KEY") and not k.startswith(("CLAUDE", "ANTHROPIC"))}
    done = subprocess.run([str(binary), "--data-dir", str(desk.state), *args], cwd=desk.project, env=clean, capture_output=True, text=True, timeout=60)
    assert (done.returncode == 0) == ok, (args, done.stdout, done.stderr)
    return done.stdout + done.stderr


def commands():
    """The same without the interface."""
    with tempfile.TemporaryDirectory(prefix="alt-contest-") as root:
        desk = Desk(root, 80, 24)
        desk.close()
        furnish(desk, Claude_Agent="asks", Codex="wrong", Antigravity="asks reaches")
        before = files(desk.project)
        assert "No contest here yet" in cli(desk, "contest")
        assert "No open contest" in cli(desk, "contest", "show", ok=False)
        cli(desk, "task", "configure-check", "test", "--", "sh", "tests/check.sh")
        everyone = [a for name in desk.homes for a in ("--source", name)]
        assert "two sources" in cli(desk, "--access", "trusted", "contest", "run", GOAL, *everyone[:2], ok=False)
        assert "Nobody" in cli(desk, "contest", "run", GOAL, "--source", "Nobody", "--source", "Codex", ok=False)
        # Without --allow-terminal nobody runs a command, and the job still ends.
        said = cli(desk, "--access", "trusted", "contest", "run", GOAL, *everyone)
        assert "--allow-terminal allows commands" in said and "names this folder itself" in said, said
        assert "passed 1 of 1" in said and "test failed: the answer is not 42" in said, said
        assert "still open" in cli(desk, "--access", "trusted", "contest", "run", GOAL, *everyone, ok=False)
        found = json.loads(cli(desk, "contest", "show", "--json"))
        assert found["finished"] and [e["state"] for e in found["entries"]] == ["done"] * 3, found
        assert files(desk.project) == before
        assert "+42" in cli(desk, "contest", "diff", "Claude Agent")
        assert "not in this contest" in cli(desk, "contest", "keep", "Nobody", ok=False)
        assert "Kept the result of" in cli(desk, "contest", "keep", "1")
        assert (desk.project / "answer.txt").read_text() == "42\n"
        cli(desk, "contest", "undo")
        assert files(desk.project) == before
        cli(desk, "contest", "redo")
        cli(desk, "contest", "close")
        assert not copies(desk) and (desk.project / "answer.txt").read_text() == "42\n"
        assert "closed" in cli(desk, "contest")

        # With it, an ordinary command runs and the one that names the folder does not.
        (desk.project / "answer.txt").write_text("0\n")
        said = cli(desk, "--access", "trusted", "contest", "run", GOAL, *everyone, "--allow-terminal", "--json")
        report = json.loads(said[said.index("{\n"):said.rindex("}") + 1])
        answers = {e["source"]: e["answer"] for e in report["entries"]}
        assert "answered with once" in answers["Claude Agent"] and "answered with no" in answers["Antigravity"], answers
        assert not (desk.project / "reached.txt").exists()
        cli(desk, "contest", "close")
    print("PASS: a contest by commands")


class Models(BaseHTTPRequestHandler):
    """Two scripted models behind an API. Both plan, edit and ask for the check."""

    def log_message(self, *_):
        pass

    def reply(self, kind, body):
        self.send_response(200)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        self.reply("application/json", json.dumps({"object": "list", "data": [{"id": m, "object": "model"} for m in ("right", "wrong")]}).encode())

    def do_POST(self):
        request = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        answer = {"right": "42\n", "wrong": "41\n"}[request["model"]]
        results = [m for m in request["messages"] if m["role"] == "tool"]
        calls = [("remember", {"kind": "plan", "text": "Read the check, then write the right answer."}),
                 ("read", {"path": "answer.txt"}),
                 ("edit", {"path": "answer.txt", "operation": "replace", "old_text": "0\n", "new_text": answer, "reason": "The check wants it"}),
                 ("run_check", {"name": "test"})]
        if len(results) < len(calls) and request.get("tools"):
            name, arguments = calls[len(results)]
            name = next(t["function"]["name"] for t in request["tools"] if t["function"]["name"].endswith(name))
            message = {"role": "assistant", "content": None, "tool_calls": [{"index": 0, "id": f"call-{len(results)}", "type": "function", "function": {"name": name, "arguments": json.dumps(arguments)}}]}
        else:
            last = json.dumps(results[-1]["content"]) if results else ""
            message = {"role": "assistant", "content": "The check was " + ("refused." if "rejected" in last else "run.")}
        finish = "tool_calls" if "tool_calls" in message else "stop"
        chunk = {"id": "x", "object": "chat.completion.chunk", "created": 1, "model": request["model"]}
        usage = {"prompt_tokens": 100, "completion_tokens": 25, "total_tokens": 125}
        if not request.get("stream"):
            return self.reply("application/json", json.dumps({**chunk, "object": "chat.completion", "choices": [{"index": 0, "message": message, "finish_reason": finish}], "usage": usage}).encode())
        parts = [{**chunk, "choices": [{"index": 0, "delta": message, "finish_reason": None}]},
                 {**chunk, "choices": [{"index": 0, "delta": {}, "finish_reason": finish}], "usage": usage}]
        self.reply("text/event-stream", "".join(f"data: {part}\n\n" for part in [*map(json.dumps, parts), "[DONE]"]).encode())


def by_engine(goose):
    """API sources work through the real engine and Alt's own tools."""
    server = ThreadingHTTPServer(("127.0.0.1", 0), Models)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    with tempfile.TemporaryDirectory(prefix="alt-contest-") as root:
        desk = Desk(root, 80, 24)
        desk.close()
        furnish(desk)
        with (desk.state / "config.toml").open("a") as config:
            for name in ("right", "wrong"):
                config.write(f'\n[profiles."API {name}"]\nprovider = "openai"\nendpoint = "http://127.0.0.1:{server.server_port}/v1"\nmodel = "{name}"\ncontext_tokens = 16384\nmax_turns = 12\n')
        cli(desk, "task", "configure-check", "test", "--", "sh", "tests/check.sh")
        both = ["contest", "run", GOAL, "--source", "API wrong", "--source", "API right"]
        # In Full access a check has no isolation, so without a yes it is not run for them.
        said = cli(desk, "--engine", goose, "--access", "trusted", *both)
        assert said.count("refused Run test; --allow-terminal allows commands") == 2, said
        found = json.loads(cli(desk, "contest", "show", "--json"))["entries"]
        assert [(e["source"], e["state"], [c["passed"] for c in e["checks"]]) for e in found] == [("API wrong", "done", [False]), ("API right", "done", [True])], found
        assert found[1]["answer"] == "The check was refused.", found
        assert (desk.project / "answer.txt").read_text() == "0\n"
        cli(desk, "contest", "keep", "API right")
        assert (desk.project / "answer.txt").read_text() == "42\n"
        cli(desk, "contest", "undo")
        cli(desk, "contest", "close")
        said = cli(desk, "--engine", goose, "--access", "trusted", *both, "--allow-terminal")
        found = json.loads(cli(desk, "contest", "show", "--json"))["entries"]
        assert "refused" not in said and found[1]["answer"] == "The check was run.", (said, found)
    server.shutdown()
    print("PASS: a contest of API models through the engine")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--goose", help="the engine, to include API sources")
    goose = parser.parse_args().goose
    jobs = [(commands,), (by_mouse, 80, 24), (by_mouse, 120, 40), (by_keys, 80, 24), (by_keys, 60, 18)]
    if goose:
        jobs.append((by_engine, goose))
    with concurrent.futures.ThreadPoolExecutor(len(jobs)) as pool:
        failed = [e for e in [job.exception() for job in [pool.submit(way, *size) for way, *size in jobs]] if e]
    for error in failed:
        traceback.print_exception(error)
    raise SystemExit(bool(failed))
