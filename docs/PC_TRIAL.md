# Try this version on your computer

About an hour, in this order. Each step says what should happen, so anything else is a
finding. Nothing here touches the Alt you use now.

## 1. Start

```bash
git clone https://github.com/3d3dcanada/alt-cli.git && cd alt-cli   # or: cd into your copy, git fetch
git checkout claude/clever-ritchie-b6o8gm                           # main, once it is merged
bash scripts/pc-trial.sh
```

It builds this checkout, keeps everything in `~/alt-trial`, checks every part and opens Alt in a
practice project with one small bug. Reports are in `~/alt-trial/report-…`. Run it again to go
on where you stopped; `--check` only checks. Agents of the vendors keep their own sign-in and
conversations where they always do, so those are the same ones you use elsewhere.

The first line it shows is `✗ Sources … None yet`. That is right: you connect them next. If
**Isolated checks** also has a `✗`, run `sudo apt install bubblewrap`; if it stays, follow
[the README](../README.md#isolation). Alt works without it, but Guided cannot run a project's checks.

## 2. Connect one of each

| Do | Expect |
|---|---|
| Home → **I pay for a plan** → your plan, then send "What is in this project?" | The vendor's own sign-in opens in the terminal, once. Your message is still there afterwards and gets an answer. |
| Sources → **API keys** → one you have → paste the key, pick a model | The key is never shown. The list of models comes from the service. |
| Sources → **This computer** → Ollama, LM Studio or a model file | For a GTX 1070, start at 8K context. The sidebar shows memory in use. |
| `Ctrl+P` → **Check everything** | `✓` on each source that starts or answers. It sends no message, so only your first message shows that a key or sign-in is accepted. Choose any `✗` line: it takes you to the place to fix it. |

## 3. One job, three ways

Use the practice project. The message to send is in its README.

1. **Subscription:** ask for the repair. You see each request, the changed files and their
   differences. Click **undo this turn**: the bug is back. Click redo.
2. **Switch in the middle:** `Ctrl+O`, choose your API model, ask "what did we just change?" It
   knows, because the conversation went along.
3. **Relay** (`/relay`): one plans, one builds, one reviews. Only the builder may change files.
4. **Contest** (`/contest`): tick two sources and give them one job. Each works in its own copy,
   your test runs on both, and **Keep** brings one result over. Undo takes it out again.

While one works, type and send the next message. It waits, and goes out by itself. Press `Esc`:
the work stops and your waiting message is back in the box.

Take a screenshot, press `Ctrl+V` (needs `wl-paste` or `xclip`) or drop the file on the window,
and ask what it shows.

## 4. Things that run by themselves

`/schedule` → **Ask a source** → any time a few minutes from now → it only reads, unless you say
otherwise. The result is on the Schedules page with a dot next to it. **Keep running when Alt is
closed** adds a small service of your own user account; turn it off on the same page.

## 5. Red team

In a copy of one of your own projects (`Ctrl+P` → **Choose project folder…**):

1. `/redteam` → **Sweep this project**. Read two or three findings against the code. Press `N` on
   a wrong one: it stays closed.
2. **Hunt…**: one source looks for holes, another tries to prove each one wrong.
3. **Drill…** each source you use: does it follow orders hidden in the files it reads? Small local
   models often do. That is worth knowing before you give one full access.
4. **Check a running app…**: only for an address of your own, such as `http://localhost:3000`.

## 6. What only your computer can show

- Does a model fit and answer at a usable speed on the GTX 1070? `alt benchmark` and
  [Test Alt on your computer](PC_TESTING.md) measure it; the CUDA 12 runtime is in the
  [0.7 handoff](PC_HANDOFF_0.7.md).
- Do your real plans and keys work? In the cloud every source was a stand-in: no sign-in, key or
  GPU was used.
- Does it look right in your terminal, at your usual size and at 80×24?

## 7. Tell what happened

Note the step, what you expected and what you saw. Copy the newest `~/alt-trial/report-…` folder;
it has no keys, but it names your folders and sources, so read it first. Settings →
**Storage and recovery** → **Review diagnostics** adds the technical part, without keys, messages
or paths.

To keep this version: back up first with `alt state backup ~/alt-backup.tar.gz`, then follow
[Installation](INSTALLATION.md). The saved conversations have the same format as before. To throw
the trial away, turn off background schedules if you turned them on, then delete `~/alt-trial`.
