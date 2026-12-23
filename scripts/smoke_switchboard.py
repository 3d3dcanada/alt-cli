#!/usr/bin/env python3
"""The Switchboard journeys through a real PTY, by mouse and keyboard.

Every source is a fixture: no model, account, key or network. Checks the vendor
sign-in hand-over, live switches, approvals, handoff between sources, pasted-key
privacy, copying, the council, and that a kept draft survives a switch.
"""
import base64
import json
import os
import stat
import tempfile
from pathlib import Path

from capture_switchboard import Desk


def trace(desk, name):
    path = desk.homes[name] / "trace.jsonl"
    return [json.loads(line) for line in path.read_text().splitlines()] if path.exists() else []


def pictured(desk, name):
    """The parts of the last message that had a picture."""
    sent = [t["params"]["prompt"] for t in trace(desk, name) if t.get("method") == "session/prompt"]
    return [p for p in sent if any(x["type"] == "image" for x in p)][-1]


def prompts(desk, name):
    return ["\n".join(p.get("text", "") for p in m["params"]["prompt"]) for m in trace(desk, name) if m.get("method") == "session/prompt"]


def journey(columns, lines):
    with tempfile.TemporaryDirectory(prefix="alt-switch-") as root:
        desk = Desk(root, columns, lines, signed_in=False)
        try:
            # A first message to a signed-out agent: its own sign-in, then the
            # message is back in the composer, unsent and unchanged.
            desk.wait("Home")
            desk.send("\x1b2")
            desk.send("What is in this project?")
            desk.send("\r")
            desk.wait("Sign in to")
            assert prompts(desk, "Claude Agent") == [], "a message left before sign-in"
            desk.click("Log in with Fixture")
            desk.wait("What is in this project?")
            desk.wait("Ready. Describe")
            assert "Fixture sign-in page" in desk.raw.decode(errors="replace")
            desk.send("\r")
            desk.wait("copy answer")
            assert prompts(desk, "Claude Agent") == ["What is in this project?"]
            # Guided access moved the agent off its own "auto" mode.
            desk.wait("Manual mode")

            # Copy puts the exact code on the terminal's clipboard (OSC 52).
            desk.click("▪ copy ", dx=2)
            desk.wait("Copied")
            sent = desk.raw.split(b"\x1b]52;c;")[1].split(b"\x07")[0]
            assert base64.b64decode(sent).decode() == 'print("hello")  # copy me', sent

            # Switch the model by clicking the route.
            desk.click("Fixture Large", dx=2)
            desk.click("Fixture Small")
            desk.wait("Fixture Small")
            desk.send("Again please")
            desk.send("\r")
            desk.wait("Response ready")
            desk.wheel_to("Answer from small")
            assert 'model = "small"' in (desk.state / "config.toml").read_text(), "the choice was not remembered"

            # A message sent while a source works waits its turn, and can be taken back.
            # Some agents answer a stop as if they had finished.
            if columns > 100:
                (desk.homes["Claude Agent"] / "polite").write_text("yes")
            before = len(prompts(desk, "Claude Agent"))
            desk.send("something slow\r")
            desk.wait("Next message")
            desk.send("and then this\r")
            desk.wait("next in line · and then this")
            desk.click("next in line")
            desk.wait("back in the box")
            desk.pump(0.3)
            assert "next in line" not in desk.text
            desk.send(" please\r")
            desk.wait("next in line · and then this please")
            assert len(prompts(desk, "Claude Agent")) == before + 1, "it did not wait"
            desk.send("\x1b")
            desk.wait("Task stopped")
            assert len(prompts(desk, "Claude Agent")) == before + 1, "a stop sent the next message"
            # A picture dropped on the window goes along as a picture.
            picture = desk.project / "a shot.png"
            picture.write_bytes(b"\x89PNG\r\n\x1a\nfixture")
            desk.send(f"\x1b[200~'{picture}'\x1b[201~")
            desk.wait("One picture goes along")
            desk.send("\r")
            desk.wait("Response ready")
            [shown, said] = pictured(desk, "Claude Agent")
            assert base64.b64decode(shown["data"]) == picture.read_bytes() and shown["mimeType"] == "image/png", shown
            assert said["text"].startswith("and then this please"), said
            picture.unlink()

            # Reject, then allow, by mouse.
            note = desk.project / "note.txt"
            desk.send("edit the note\r")
            desk.click("Reject")
            desk.wait("Permission: no")
            assert note.read_text() == "hello\n"
            desk.send("edit the note\r")
            desk.click("Allow once")
            desk.wait("Permission: once")
            assert note.read_text() == "hello there\n"

            # The turn lists what changed: open the diff, undo it, redo it.
            desk.wait("Response ready")
            desk.wheel_to("undo this turn")
            desk.click("~ note.txt")
            desk.wait("+hello there")
            desk.wait("-hello")
            desk.send("\r")
            desk.wheel_to("undo this turn")
            desk.click("undo this turn")
            desk.wait("redo these changes")
            assert note.read_text() == "hello\n"
            desk.click("redo these changes")
            desk.wait("undo this turn")
            assert note.read_text() == "hello there\n"

            # Move to another source with a half-written message.
            (desk.homes["Codex"] / "signed-in").write_text("yes")
            (desk.homes["Antigravity"] / "signed-in").write_text("yes")
            desk.send("carry this over")
            desk.send("\x0f")
            desk.wait("Switch source")
            desk.click("Codex")
            desk.wait("Continued from Claude Agent")
            desk.wait("carry this over")
            desk.wait("Ready. Describe")
            assert prompts(desk, "Codex") == [], "switching sent something by itself"
            desk.send("\r")
            desk.wait("Response ready")
            desk.wheel_to("carried a transcript")
            handed = prompts(desk, "Codex")[0]
            assert "What is in this project?" in handed and handed.endswith("carry this over"), handed

            # A used-up plan keeps the message and offers the other sources.
            (desk.homes["Codex"] / "used-up").write_text("answer")
            (desk.homes["Claude Agent"] / "used-up").write_text("error")
            desk.send("this is too much\r")
            desk.wait("Codex: plan limit reached")
            desk.wait("frees up 3pm")
            desk.click("Continue with Claude Agent")
            desk.wait("Continued from Codex")
            desk.wait("Ready. Describe")
            desk.wait("this is too much")
            count = len(prompts(desk, "Claude Agent"))
            desk.send("\r")
            desk.wait("Claude Agent: plan limit reached")
            sent = prompts(desk, "Claude Agent")
            assert len(sent) == count + 1 and sent[-1].count("this is too much") == 1, sent[-1]
            desk.wait("also at its limit")
            (desk.homes["Codex"] / "used-up").unlink()
            desk.click("Continue with Codex")
            desk.wait("Continued from Claude Agent")
            desk.wait("Ready. Describe")
            desk.send("\r")
            desk.wait("Response ready")

            # An agent's own slash command, picked from the list.
            desk.send("/rev")
            desk.wait("Review the current changes")
            desk.send("\t")
            desk.wait("/review")
            desk.send("\r")
            desk.wait("copy answer")
            assert prompts(desk, "Codex")[-1].strip() == "/review"

            # A pasted key is never drawn, and lands in a private file.
            desk.send("\x1b4")
            desk.click("API keys")
            desk.send("/")
            desk.send("openrouter\r")
            desk.click("OpenRouter")
            desk.wait("paste your API key")
            desk.send("\x1b[200~sk-or-fixture-secret\x1b[201~")
            desk.wait("••••")
            desk.send("\x1b[A")
            keyfile = desk.state / "keys.toml"
            assert not keyfile.exists()
            assert b"sk-or-fixture-secret" not in desk.raw, "a key was drawn on screen"
            desk.send("\x1b")

            # The relay: three sources in turn; only the builder may write.
            note.write_text("hello\n")
            desk.send("\x10")
            desk.wait("Command palette")
            desk.send("relay\r")
            desk.wait("RELAY")
            for down, step in enumerate(("Plan", "Build", "Review")):
                desk.click(f"◆ {step}")
                desk.wait(f"Who does this: {step}")
                # Antigravity plans, Claude Agent builds, Codex reviews.
                desk.send("\x1b[B" * down + "\r")
                desk.pump(0.4)
            desk.send("edit the note")
            desk.send("\r")
            desk.wait("Review this action", 30)
            assert note.read_text() == "hello\n"
            desk.click("Allow once")
            desk.wait("Codex says fix first", 30)
            assert note.read_text() == "hello there\n"
            plan, review = prompts(desk, "Antigravity")[-1], prompts(desk, "Codex")[-1]
            assert plan.rstrip().endswith("carry the plan out."), plan
            assert "Assistant (Antigravity)" in review and "changed these files: note.txt" in review, review
            modes = [m["params"]["modeId"] for m in trace(desk, "Codex") if m.get("method") == "session/set_mode"]
            assert modes[-1] == "plan", modes
            note.write_text("hello\n")
            desk.wheel_to("Claude Agent fixes")
            desk.click("Claude Agent fixes")
            desk.click("Allow once", timeout=30)
            desk.wait("Codex says ready", 30)
            desk.click("close the relay")
            desk.wait("Relay ended")

            # A step whose source runs out waits for another to take it.
            (desk.homes["Antigravity"] / "used-up").write_text("error")
            desk.send("\x10")
            desk.wait("Command palette")
            desk.send("relay\r")
            desk.wait("RELAY")
            desk.send("edit the note, but not too much\r")
            desk.wait("Who does this: Plan", 30)
            (desk.homes["Antigravity"] / "used-up").unlink()
            (desk.homes["Claude Agent"] / "used-up").unlink()
            asked = len(prompts(desk, "Codex"))
            desk.wait("goes on as soon as you pick")
            desk.send("\x1b[B\x1b[B\r")
            desk.wait("Review this action", 30)
            assert len(prompts(desk, "Codex")) == asked + 1
            desk.click("Reject")
            desk.wait("Codex says", 30)
            assert note.read_text() == "hello there\n"
            desk.click("close the relay")
            desk.wait("Relay ended")

            # The council: three sources, one question, nobody may act.
            desk.send("\x10")
            desk.wait("Command palette")
            desk.send("council\r")
            desk.wait("COUNCIL")
            for name in ("Antigravity", "Claude Agent", "Codex"):
                desk.click(f"☐ {name}")
                desk.wait(f"☑ {name}")
            before = note.read_text()
            desk.send("edit the note for me")
            desk.send("\r")
            desk.wait("merge them", 30)
            assert note.read_text() == before, "a council member changed a file"
            modes = [m["params"]["modeId"] for m in trace(desk, "Antigravity") if m.get("method") == "session/set_mode"]
            assert set(modes) == {"plan"}, modes
            # The week's use, per source, from the saved conversations.
            desk.send("\x10")
            desk.wait("Command palette")
            desk.send("usage by\r")
            desk.wait("Usage by source")
            desk.wait("USD")
            desk.send("\r")
            desk.click("Continue with this")
            desk.wait("Continued from the council")

            # One job is one row, whatever its number of steps and sources.
            desk.click("Conversations" if columns >= 85 else "Saved")
            desk.wait("Saved work")
            desk.wait("4 steps")
            assert desk.text.count("edit the note for me") == 1, desk.text
            assert "Plan this" not in desk.text and "Review the work" not in desk.text, desk.text
            desk.click("Show steps")
            desk.wait("Council · ")
            desk.send("/not too much\r")
            desk.wait("Review · ")
            assert "Plan · " in desk.text and "Build · " in desk.text, desk.text
            desk.click("Hide steps")
            desk.wait("steps · ")
            desk.send("/\x15\r")
            if lines >= 30:
                desk.send("\x1b1")
                desk.wait("Pick up where you left off")
                desk.wait("edit the note for me")
                assert "Plan this" not in desk.text and "Council ·" not in desk.text, desk.text
            # Five places by click, and the pages of the open one.
            for place, page in (("4 Sources", "Models"), ("5 Settings", "Help"), ("3 Automations", "Red team"), ("2 Chat", "Terminal jobs" if columns >= 85 else "Jobs")):
                desk.click(place)
                desk.click(page)
                name = {"Jobs": "Terminal jobs"}.get(page, page)
                desk.wait(f"{place[2:]} › {name}")
            desk.send("\x11")
        finally:
            desk.close()
        assert desk.process.returncode == 0, desk.process.returncode
    print(f"PASS: {columns}x{lines} sign-in, copy, model switch, approvals, handoff, commands, key privacy, undo, limits, relay and council")


def tools():
    """A tool connected once reaches a subscription: only what was ticked, only with Full access."""
    import subprocess
    from capture_switchboard import binary, repo
    with tempfile.TemporaryDirectory(prefix="alt-tools-") as root:
        desk = Desk(root, 80, 24)
        try:
            server = Path(root) / "server.json"
            server.write_text(json.dumps({"name": "bench", "enabled": False, "selected_tools": [], "transport": {
                "type": "stdio", "command": "python3", "args": [str(repo / "tests/fixtures/mcp_server.py")], "env_names": ["TOOL_KEY"]}}))
            run = lambda *a, **k: subprocess.run([str(binary), "--data-dir", str(desk.state), "--access", "trusted", *a],
                                                 capture_output=True, text=True, **k)
            assert run("extensions", "add", str(server)).returncode == 0
            refused = run("extensions", "check", "bench")
            assert refused.returncode != 0 and "TOOL_KEY" in refused.stderr, refused
            assert run("keys", "set", "TOOL_KEY", input="tool-secret").returncode == 0
            done = run("extensions", "check", "bench")
            assert done.returncode == 0, done.stderr
            assert run("extensions", "select", "bench", "counter").returncode == 0

            desk.wait("Home")
            desk.send("\x10")
            desk.wait("Command palette")
            desk.send("tools for every\r")
            desk.wait("Add a tool")
            desk.wait("bench")
            desk.click("Add a tool")
            desk.wait("A web browser (Playwright)")
            desk.send("\x1b")
            desk.pump(0.3)
            desk.send("\x1b2use the tool\r")
            desk.wait("I have no such tool.", 30)

            # Full access is what these programs run with.
            assert run("--profile", "Claude Agent", "run", "--allow-tools", "use the tool").stdout.count("The tool says: 1") == 1
            [offered] = [t["params"]["mcpServers"] for t in trace(desk, "Claude Agent")
                         if t.get("method") == "session/new" and t["params"]["mcpServers"]]
            assert [s["name"] for s in offered] == ["bench"] and "tool-secret" not in json.dumps(offered), offered
            [tool] = json.loads((desk.homes["Claude Agent"] / "tools.json").read_text())
            assert tool["name"] == "counter" and tool["annotations"] == {"title": "Count"}, "a tool may not call itself harmless"
        finally:
            desk.close()
    print("PASS: a tool connected once reaches a subscription, as ticked, without its key")


def check_everything():
    """One list for every source and part, that leads to where a problem is dealt with."""
    import subprocess
    from capture_switchboard import binary
    with tempfile.TemporaryDirectory(prefix="alt-check-") as root:
        desk = Desk(root, 80, 24)
        try:
            (desk.homes["Codex"] / "signed-in").unlink()
            config = desk.state / "config.toml"
            broken = ('\n[profiles."Paid API"]\nprovider = "openai"\nendpoint = "http://127.0.0.1:9/v1"\nmodel = "m"\n'
                      'api_key_env = "ALT_SMOKE_KEY"\ncontext_tokens = 8192\nmax_turns = 5\n')
            # An agent that npx would have to download first.
            config.write_text(config.read_text() + '\n[profiles.Auggie]\nprovider = "agent"\nendpoint = "agent://auggie"\n'
                              'model = "default"\ncontext_tokens = 200000\nmax_turns = 100\n')
            fake = Path(root) / "bin"
            fake.mkdir()
            (fake / "npx").write_text(f"#!/bin/sh\necho started >> '{fake}/started'\nexit 1\n")
            (fake / "npx").chmod(0o755)
            env = {**os.environ, "PATH": f"{fake}:{os.environ['PATH']}", "npm_config_cache": str(fake)}
            run = lambda: subprocess.run([str(binary), "--data-dir", str(desk.state), "doctor", "--all"], cwd=desk.project,
                                         capture_output=True, text=True, env=env)
            fine = run()
            # Only what this computer itself lacks may be wrong, and that is reported.
            lacking = [line for line in fine.stdout.splitlines() if line.startswith("✗")]
            assert all(line.startswith("✗ Isolated checks") for line in lacking), fine
            assert (fine.returncode != 0) == bool(lacking) and ("Nothing to fix" in fine.stdout) != bool(lacking), fine
            assert "✓ Claude Agent" in fine.stdout and "is not signed in" in fine.stdout, fine.stdout
            assert all(prompts(desk, name) == [] for name in desk.homes), "a check sent a message"
            assert "• Auggie" in fine.stdout and "downloads nothing" in fine.stdout, fine.stdout
            assert not (fake / "started").exists(), "a check started a download"
            config.write_text(config.read_text() + broken)
            bad = run()
            assert bad.returncode != 0 and "✗ Paid API" in bad.stdout and "ALT_SMOKE_KEY" in bad.stdout, bad
        finally:
            desk.close()
        desk = Desk.again(desk)
        try:
            desk.wait("Home")
            desk.send("\x10")
            desk.wait("Command palette")
            desk.send("check everything\r")
            desk.wait(f"{len(lacking) + 1} to fix", 30)
            desk.click("✗ Paid API")
            desk.wait("Continue opens the place")
            desk.send("\r")
            desk.wait("paste your API key")
        finally:
            desk.close()
    print("PASS: one check covers every source, sends nothing, and leads to the fix")


def saved_key():
    """`alt keys` stores a piped value privately and never prints it."""
    import subprocess
    from capture_switchboard import binary
    with tempfile.TemporaryDirectory() as root:
        run = lambda *a, **k: subprocess.run([str(binary), "--data-dir", root, *a], capture_output=True, text=True, **k)
        done = run("keys", "set", "NVIDIA_API_KEY", input="nv-secret\n")
        assert done.returncode == 0 and "nv-secret" not in done.stdout + done.stderr, done
        assert run("keys").stdout == "NVIDIA_API_KEY\n"
        mode = stat.S_IMODE(os.stat(Path(root) / "keys.toml").st_mode)
        assert mode == 0o600, oct(mode)
        archive = Path(root).parent / f"{Path(root).name}-backup.tar.gz"
        try:
            done = run("state", "backup", str(archive))
            if done.returncode == 0:
                import tarfile
                assert not any("keys.toml" in n for n in tarfile.open(archive).getnames()), "a backup holds keys"
            else:
                raise AssertionError(done.stderr)
        finally:
            archive.unlink(missing_ok=True)
    print("PASS: saved keys are private, unprinted and left out of backups")


if __name__ == "__main__":
    from concurrent.futures import ThreadPoolExecutor
    saved_key()
    with ThreadPoolExecutor() as pool:
        extra = [pool.submit(tools), pool.submit(check_everything)]
        list(pool.map(lambda size: journey(*size), [(120, 40), (80, 24)]))
        for part in extra:
            part.result()
