# Contest

A contest gives the same job to two to four of your sources. Each one works in its own copy
of your project. Your project's own checks then run on every result, and you see who passed,
how long it took, what it cost and what was changed. Your project stays as it is until you
keep a result, and keeping can be undone.

Open **Automations → Contest**, `Ctrl+P`, Settings → Models, or type `/contest`.

![A finished contest](screenshots/switchboard/contest-finished-120x40.png)

## Start one

1. Tick two to four sources, or press `F2`. Each one counts against its own plan or key.
2. **Checks** shows what will decide. If your project has none yet, the row lets you choose or
   type one, for example `npm test`. Without a check a contest still runs, but then only you
   can say who did better.
3. Write the job and press Enter.

**Time** is the longest one source may work: one hour unless you change it. Time it waits for
your answer does not count. **Access** is the same setting as in a conversation. A contest needs
Guided changes or Full access, because every source edits files.

Models on this computer take turns, since two rarely fit in memory. If your open conversation
uses such a model too, Alt disconnects it first; it connects again with your next message.

## While it runs

- Edits inside a source's own copy need no answer. Everything else is asked, with the whole
  request on the page: **Allow once**, **No**, or **Allow the rest** for every source until the
  contest ends.
- An API or local model may ask Alt to run your checks. With Guided changes they run isolated and
  need no answer. With Full access they are not isolated, so that is asked too.
- A request that names your project itself instead of the copy is marked, and is asked even
  after **Allow the rest**.
- `X` stops one source, `Esc` stops all. What a stopped source changed stays readable.
- You can use the rest of Alt meanwhile. The top line says when a source asks something.
- If you close Alt, the contest stops. The next Alt shows what each source had by then.

## Who did best

Results are ranked by the project's checks, then by time:

1. passed every check, with the tests as they were
2. passed every check, but changed what the checks rest on (marked `!`): an existing test, the
   settings of the test tool, or a script that a check runs
3. failed a check
4. not checked
5. changed nothing, was stopped or dropped out

Only the first kind can get the star. What a source says about its own work changes nothing.
Alt knows tests and their settings by their usual names and places, so it cannot notice every way
to weaken a check. Read the changes of a result before you keep it.

A check that names your project by its full path is turned to the copy. A script that has the
full path written inside it is not: it would test your project instead of the result.

Alt also runs the checks on your untouched project. If they passed there too, it says so: then
they show that nothing broke, not that the job is done.

## Keep a result

**Keep** puts the changes of one result into your project as one step. **Undo** takes them out
again and **Redo** puts them back. Alt asks first when the result is not the best one.

Nothing is written if one of those files changed in your project since the contest began. Alt
names the file, and your version stays. If other files changed, Alt says so; run your checks
again then. If a file cannot be written, Alt puts back what it had written before it. Should your
computer stop in the middle, the page says that only part was kept, and **Undo** takes it out.

Alt brings over text files that it can also undo. Large and binary files are listed on the
result, but stay in the copy. So do files your project does not track as its own, such as
`node_modules`: install new packages again after keeping a result.

**Go on with …** opens a conversation with that source, starting from the job and its answer.

**Close** deletes the copies. The result stays under **Earlier contests**, and the
conversations under Archived. A project has one open contest at a time. If Alt cannot delete a
copy, for example because a command left files of another user in it, the page names the folder.

## What is in a copy

The whole folder, so that it builds and runs like the project: untracked files, installed
packages, git history and settings such as `.env`. **A source can read what is in its copy**, as
it could in your project.

Left out: `target` beside a `Cargo.toml`, `__pycache__` and other marked caches, git's locks and
extra worktrees, and Alt's own data. Links into your project point into the copy instead; a link
to somewhere else still leads there. Python environments are changed to use the copy. Files your
account cannot read are left out and named.

A copy holds at most 4 GB and 200,000 files, and your project at most 4,096 files of its own,
without installed packages and build folders. Alt says so before anybody starts, and keeps 1 GB
of your disk free. Copies are in Alt's data folder under `copies`, readable only by you. They are
not part of a backup.

## What this does not protect

A copy is a folder, not a sandbox.

- A command you allow runs with your account's rights and can reach the rest of your computer.
- Alt notices your project's path in a request. It cannot notice a command that builds the path
  some other way.
- `git push` is switched off in a copy, also where your own git settings redirect pushes. A
  command that changes git's settings first could still push.
- A vendor's agent describes its own requests, and may have settings of its own that allow
  commands without asking.
- Sources share this computer, so two that need the same port can disturb each other. The checks
  run one result at a time.

## Command line

```bash
alt contest run "Fix the failing test" --source Claude --source Codex
alt contest                       # contests in this folder
alt contest show                  # the open one; --json for scripts
alt contest diff Codex
alt contest keep Codex            # or the number from the list
alt contest undo                  # also: redo, close
```

Nobody can answer there, so requests are refused. `--allow-terminal` allows commands, except
those that name the folder itself. `--minutes` sets the time limit, and `alt --access guided` or
`trusted` before `contest` sets the access for one run.
