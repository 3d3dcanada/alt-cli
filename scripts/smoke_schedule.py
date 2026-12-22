#!/usr/bin/env python3
"""Schedules end to end: made by clicking and by command, run unattended, undone.

Fixture agents only. The service manager is a stand-in that records its calls.
"""
import json
import os
import shutil
import subprocess
import tempfile
import time
from pathlib import Path

from capture_switchboard import Desk, binary


def cli(desk, *args, ok=True, env=None):
    clean = {k: v for k, v in os.environ.items() if not k.endswith("_API_KEY") and not k.startswith(("CLAUDE", "ANTHROPIC"))}
    done = subprocess.run([str(binary), "--data-dir", str(desk.state), *args], cwd=desk.project, env={**clean, **(env or {})}, capture_output=True, text=True, timeout=40)
    assert (done.returncode == 0) == ok, (args, done.stdout, done.stderr)
    return done.stdout + done.stderr


def saved(desk):
    path = desk.state / "schedules.json"
    return {s["name"]: s for s in json.loads(path.read_text())} if path.exists() else {}


def until(check, what, seconds=30):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        found = check()
        if found:
            return found
        time.sleep(0.1)
    raise AssertionError(what)


def commands():
    with tempfile.TemporaryDirectory(prefix="alt-sched-") as root:
        desk = Desk(root, 100, 30)
        desk.close()  # Alt itself is closed for all of this.
        note = desk.project / "note.txt"
        cli(desk, "schedule", "add", "Bad", "--when", "sometimes", "--run", "true", ok=False)
        assert "every weekday" not in cli(desk, "schedule", "add", "Read", "--when", "every day at 9:00", "--ask", "edit the note")
        cli(desk, "schedule", "add", "Edit", "--when", "hourly", "--ask", "edit the note", "--reach", "edit")
        cli(desk, "schedule", "add", "Shell", "--when", "*/5 * * * *", "--run", "echo it ran; pwd")
        cli(desk, "schedule", "add", "Shell", "--when", "hourly", "--run", "true", ok=False)

        def finish(name):
            def look():
                cli(desk, "schedule", "tick")
                run = saved(desk)[name]["runs"][-1]
                return run if run["state"] != "running" else None
            return until(look, f"{name} never finished: {saved(desk)[name]}")

        # Read only: the agent asked to edit and was refused.
        cli(desk, "schedule", "now", "Read")
        run = finish("Read")
        assert run["state"] == "ok" and run["session"] and run["unread"], run
        assert note.read_text() == "hello\n"
        # The message never shows in the process list or the job's command.
        job = json.loads((desk.state / "jobs" / run["job"] / "job.json").read_text())
        assert "edit the note" not in json.dumps(job)

        # Edit: allowed inside the project, and undo covers it.
        cli(desk, "schedule", "now", "edit")
        run = finish("Edit")
        assert run["state"] == "ok", run
        assert note.read_text() == "hello there\n"
        exported = cli(desk, "export", run["session"])
        assert '"changes"' in exported, exported[-400:]

        # A due slot runs exactly once, however many runners look at it.
        path = desk.state / "schedules.json"
        everything = json.loads(path.read_text())
        for s in everything:
            if s["name"] == "Shell":
                s["handled"] -= 600
        path.write_text(json.dumps(everything))
        racers = [subprocess.Popen([str(binary), "--data-dir", str(desk.state), "schedule", "tick"], stdout=subprocess.DEVNULL) for _ in range(6)]
        assert all(r.wait(20) == 0 for r in racers)
        run = finish("Shell")
        assert run["state"] == "ok" and len(saved(desk)["Shell"]["runs"]) == 1, saved(desk)["Shell"]
        assert "it ran" in cli(desk, "jobs", "logs", run["job"])

        # The background service: a unit of the user's own, and a runner that works.
        fake = Path(root) / "bin"
        fake.mkdir()
        (fake / "systemctl").write_text(f'#!/bin/sh\necho "$@" >> {root}/calls\n')
        (fake / "systemctl").chmod(0o755)
        home = {"PATH": f"{fake}:{os.environ['PATH']}", "HOME": root, "XDG_CONFIG_HOME": f"{root}/cfg"}
        # A source whose key only this shell has would fail there, so Alt says so.
        config = desk.state / "config.toml"
        plain = config.read_text()
        config.write_text(plain + '\n[profiles."Paid"]\nprovider = "openai"\nendpoint = "http://127.0.0.1:9/v1"\nmodel = "m"\n'
                          'api_key_env = "ALT_SMOKE_KEY"\ncontext_tokens = 8192\nmax_turns = 5\n')
        cli(desk, "--profile", "Paid", "schedule", "add", "Paid check", "--when", "daily at 4", "--ask", "hello")
        said = cli(desk, "schedule", "background", "on", env={**home, "ALT_SMOKE_KEY": "fixture"})
        assert "Save ALT_SMOKE_KEY in Alt" in said and "fixture" not in said, said
        cli(desk, "schedule", "remove", "Paid check")
        config.write_text(plain)
        (unit,) = Path(root, "cfg/systemd/user").glob("alt-schedules-*.service")
        # A second Alt with its own data has its own service, and leaves this one alone.
        second = Path(root, "second")
        run = lambda state: subprocess.run([str(binary), "--data-dir", str(second), "schedule", "background", state], cwd=desk.project,
                                           env={**os.environ, **home}, capture_output=True, text=True, check=True)
        run("on")
        assert len(list(unit.parent.glob("alt-schedules-*.service"))) == 2
        run("off")
        assert unit.exists() and len(list(unit.parent.glob("alt-schedules-*.service"))) == 1
        assert f'--data-dir "{desk.state}" schedule watch' in unit.read_text() and str(fake) in unit.read_text()
        program = Path(root, "installed-alt")
        shutil.copy2(binary, program)
        watcher = subprocess.Popen([str(program), "--data-dir", str(desk.state), "schedule", "watch"], stdout=subprocess.DEVNULL)
        try:
            until(lambda: (desk.state / "schedules.runner").exists(), "the runner left no mark")
            time.sleep(0.3)
            cli(desk, "schedule", "watch", ok=False)
            assert "background on" not in cli(desk, "schedule")
            # An update replaces the program under the runner; what is due still starts.
            shutil.copy2(binary, Path(root, "new-alt"))
            os.replace(Path(root, "new-alt"), program)
            cli(desk, "schedule", "add", "After update", "--when", "hourly", "--ask", "hello")
            everything = json.loads(path.read_text())
            for s in everything:
                if s["name"] == "After update":
                    s["handled"] -= 3600
            path.write_text(json.dumps(everything))
            run = until(lambda: next((r for r in saved(desk)["After update"]["runs"] if r["state"] != "running"), None), "nothing ran after the update", 60)
            assert run["state"] == "ok", run
        finally:
            watcher.terminate()
            assert watcher.wait(10) == 0
        assert not (desk.state / "schedules.runner").exists()
        cli(desk, "schedule", "background", "off", env=home)
        assert not unit.exists()
        calls = Path(root, "calls").read_text()
        assert f"--user enable {unit.name}" in calls and "--user disable --now" in calls
        cli(desk, "schedule", "pause", "Shell")
        assert "paused" in cli(desk, "schedule")
        cli(desk, "schedule", "remove", "Shell")
        assert "Shell" not in saved(desk)
    print("PASS: schedules by command run once, unattended, inside their limits")


def clicks(columns, lines):
    with tempfile.TemporaryDirectory(prefix="alt-sched-") as root:
        desk = Desk(root, columns, lines)
        try:
            desk.wait("Home")
            desk.send("\x10")
            desk.wait("Command palette")
            desk.send("schedules\r")
            desk.wait("Nothing is scheduled yet")
            desk.click("Morning summary")
            desk.wait("Who should answer?")
            desk.click("Codex")
            desk.wait("Message to send")
            desk.send(" Also edit the note.\r")
            desk.wait("When?")
            desk.click("Another time")
            desk.wait("When should it run?")
            desk.send("\x15" + "\x7f" * 40 + "now and then\r")
            desk.wait("could not read")
            desk.wait("now and then")
            desk.send("\x7f" * 40 + "every 2 hours\r")
            desk.wait("What may it do?")
            desk.click("Edit project files")
            desk.wait("Name this schedule")
            desk.send("\r")
            desk.wait("every 2 hours")
            made = saved(desk)["Morning summary"]
            assert made["cron"] == "0 */2 * * *" and made["reach"] == "edit" and made["task"]["source"] == "Codex", made
            desk.click("Run now")
            desk.wait("Morning summary finished", 30)
            assert (desk.project / "note.txt").read_text() == "hello there\n"
            desk.wait("ok")
            # Its answer is a conversation, undo included.
            desk.send("\r")
            desk.wait("Ready. Describe", 20)
            desk.wheel_to("undo this turn")
            desk.click("undo this turn")
            desk.wait("redo these changes")
            assert (desk.project / "note.txt").read_text() == "hello\n"
            desk.send("\x10")
            desk.wait("Command palette")
            desk.send("schedules\r")
            desk.wait("SCHEDULES")
            desk.click("Pause")
            desk.wait("paused")
            desk.click("Edit")
            desk.wait("Edit Morning summary")
            desk.click("Time limit")
            desk.click("Remove")
            desk.wait("Remove Morning summary?")
            desk.send("\t\r")
            until(lambda: (desk.pump(0.1), not saved(desk))[1], "not removed")
            desk.send("\x11")
        finally:
            desk.close()
    print(f"PASS: {columns}x{lines} make, fail to parse, run, open, undo, pause, edit and remove a schedule")


if __name__ == "__main__":
    from concurrent.futures import ThreadPoolExecutor

    with ThreadPoolExecutor(3) as pool:
        for job in [pool.submit(commands), pool.submit(clicks, 80, 24), pool.submit(clicks, 120, 40)]:
            job.result()
