#!/usr/bin/env python3
"""Independent check for the to-do CLI project: 8 assertions through subprocess.
Usage: python3 -I todo_check.py <project folder>. Prints PASS or the first failure."""
import json
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

project = Path(sys.argv[1]).resolve()
work = Path(tempfile.mkdtemp(prefix="todo-check-"))
shutil.copy(project / "todo.py", work / "todo.py")


def run(*args):
    return subprocess.run([sys.executable, "-I", "todo.py", *args], cwd=work, capture_output=True, text=True, timeout=30)


def lines():
    return [l.strip() for l in run("list").stdout.splitlines() if l.strip()]


try:
    assert run("add", "buy milk").returncode == 0, "1 add returns 0"
    assert run("add", "walk dog").returncode == 0, "2 second add returns 0"
    assert lines() == ["1 [ ] buy milk", "2 [ ] walk dog"], f"3 list format: {lines()}"
    assert run("done", "1").returncode == 0 and lines()[0] == "1 [x] buy milk", f"4 done marks item: {lines()}"
    assert run("remove", "2").returncode == 0 and lines() == ["1 [x] buy milk"], f"5 remove deletes: {lines()}"
    stored = json.loads((work / "todo.json").read_text())
    assert "buy milk" in json.dumps(stored), "6 todo.json holds the items"
    bad = run("done", "99")
    assert bad.returncode != 0 and (bad.stderr or bad.stdout).strip(), "7 unknown id: message and non-zero exit"
    assert (project / "test_todo.py").is_file(), "8 tests included in test_todo.py"
except (AssertionError, FileNotFoundError, json.JSONDecodeError, IndexError, subprocess.TimeoutExpired) as error:
    print(f"FAIL: {error}")
    sys.exit(1)
finally:
    shutil.rmtree(work, ignore_errors=True)
print("PASS")
