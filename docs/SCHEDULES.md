# Schedules

A schedule sends a message to one of your sources, or runs a command, at set times.
Open **Schedules** from the sidebar, `Ctrl+P`, Settings → Tools & access, or type `/schedule`.

![Schedules](screenshots/switchboard/schedules-120x40.png)

## Make one

Click an example or **New**, then answer: what to run, who answers, when, what it may do,
and a name. Alt keeps what you typed if a time cannot be read.

Times are this computer's own. Write them in words (`every day at 9:00`,
`weekdays at 8:30`, `every 2 hours`, `monday at 10:00`) or as five cron fields.

What an asked source may do, since nobody is there to approve:

| Choice | Effect |
|---|---|
| Only read | Every request to change something is refused. The default. |
| Edit project files | Edits inside the project are allowed and can be undone. Commands, deletions, `.git` and other folders are refused. |
| Anything, without asking | Commands and network use with your own permissions. |

A vendor's agent describes its own requests, and Alt judges them by that description. It
is a limit on what Alt approves, not a sandbox.

A scheduled command always runs with your own permissions.

## What happens when it runs

- Each run of a message is a saved conversation. Open it from the page to read it, continue
  it, or undo its edits. A command's output is a terminal job.
- One scheduled job runs at a time; others wait. A slot never runs twice, even with several
  Alt windows open. A slot that comes while its own last run is still going is dropped.
- If the computer was off, a missed slot runs once when it can, within 24 hours. Turn that
  off under **Edit**.
- A run stops at its time limit (30 minutes unless you change it).
- A plan or key at its limit makes the run fail. Alt does not switch to another source.

## With Alt closed

Schedules run while Alt is open. The line at the top of the page also turns on a small
background service in your own account: a systemd user unit named `alt-schedules-…`, one for each Alt data folder,
without administrator rights. It starts when you log in. Where systemd is not available,
Alt shows a line to add to your crontab.

The service cannot see keys that are only set in your shell; save those in Alt. An update of the
`alt` program in the same place needs nothing. If you move it, turn the service off and on again.

## Command line

```bash
alt schedule                                   # list
alt schedule add "Morning" --when "weekdays at 8:30" --ask "What changed since yesterday?"
alt schedule add "Tidy" --when "friday at 16:00" --profile Codex --reach edit --ask "Fix the lint warnings"
alt schedule add "Backup" --when "0 12 * * 0" --run 'alt state backup "$HOME/alt-$(date +%F).tar.gz"'
alt schedule now Morning                       # also: pause, resume, remove
alt schedule background on                     # or off
```

They belong to the folder you add them in and are saved in `schedules.json` in Alt's data
folder, which a backup includes.
