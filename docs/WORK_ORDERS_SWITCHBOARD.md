# Switchboard work orders

Owner direction (2026-12-22): build Alt out far beyond what it is, with a unique clickable
interface that works with any subscription and any API. Built on
`pc/0.9-2026-11-19` (`ddd49ee`), the newest pushed version. Fixtures only: no keys, no GPU.

| Order | Deliverable | Result |
|---|---|---|
| S01 | Subscriptions through vendors' own agents | `src/agents.rs`; 45 registry agents plus any command; checksum-verified installs; sign-in hand-over; plan-billing guard |
| S02 | Any API | `src/keys.rs`, `src/anthropic.rs`, 35 presets |
| S03 | Switchboard, route line, live switching and handoff | `src/tui/sources.rs`, `src/tui/board.rs` |
| S04 | Conversation | `src/tui/markdown.rs`; copy, resend, fold, `/`, `@`, pointer scrolling; new Home |
| S05 | Council | `src/tui/council.rs` |
| S06 | Docs, screenshots, gates | this file, [Sources](SOURCES.md), [screens](screenshots/switchboard/) |
| S07 | Undo for every source | `turns.rs`, `tui/turns.rs` |
| S08 | Continue elsewhere when a plan or key runs out | `limits.rs`, `tui/limit.rs` |
| S09 | Relay: plan, build and review by different sources | `tui/relay.rs` |
| S10 | Interface that fits the source in use; usage per source | `usage.rs`, `tui/view.rs` |
| S11 | Schedules: messages and commands at set times | `schedule.rs`, `tui/schedules.rs`, [Schedules](SCHEDULES.md) |
| S12 | Red team: sweep, app check, scanners, findings, reports; ask before a project starts programs | `redteam/`, `tui/redteam.rs`, [Red team](RED_TEAM.md) |
| S13 | Injection drill: does a source follow orders hidden in files | `redteam/drill.rs`, [Red team](RED_TEAM.md#drill-a-source) |
| S14 | Hunt: look, challenge and fix across sources; also on a schedule | `redteam/claims.rs`, `tui/relay.rs`, [Red team](RED_TEAM.md#let-models-hunt) |
| S15 | Defects found by three independent reviews | `tui/draft.rs`, `workspace.rs`, `turns.rs`, `project.rs`, `config.rs`, `inference.rs`; [changelog](../CHANGELOG.md) |
| S16 | Messages that wait their turn, pictures, MCP tools for subscriptions too | `pictures.rs`, `extensions.rs`, `tui/draft.rs`, [Sources](SOURCES.md#messages-pictures-and-tools) |
| S17 | One check for every source and part; trial on the owner's computer | `preflight.rs`, `tui/preflight.rs`, `scripts/pc-trial.sh`, [Trial](PC_TRIAL.md) |
| S18 | Two independent reviews of S12 to S17: 24 findings, fixed with a test for each | `redteam/`, `workspace.rs`, `preflight.rs`, `extensions.rs`, `pictures.rs` |
| S19 | Five places instead of 15 pages; Home and Conversations list a job once | `tui/places.rs`, `tui/nav.rs`, `store.rs`, [Guide](WORKSPACE_GUIDE.md#five-places) |
| S20 | Contest: several sources do one job in their own copies, the project's checks rank them, one result is kept and can be undone | `contest/`, `tui/contest.rs`, `tui/scoreboard.rs`, [Guide](CONTEST.md) |

## How it was checked

- `scripts/smoke_switchboard.py` drives the real program at 120×40 and 80×24, by mouse and
  keyboard, against `tests/fixtures/acp_agent.py`: sign-in, copying, model switch,
  reject/allow, handoff, commands, key privacy, council, reviewing, undoing and redoing a message, limits and the relay.
- `scripts/smoke_schedule.py`: schedules by command and by clicking, refused and allowed edits,
  racing runners, the background service against a stand-in `systemctl`.
- `scripts/smoke_contest.py`: a contest by mouse, by keys (down to 60×18) and by commands, with
  stand-ins that ask, stay idle, get it wrong, change the test or name the project itself.
  With `--goose` two scripted API models also compete through the real engine.
- `tests/agents.rs` covers the protocol; `tests/anthropic.rs` checks the Messages API
  exchange against a scripted server.
- Real agent programs were started without an account: Claude, Codex, Gemini CLI, Copilot
  and Antigravity answered the handshake. Preset addresses were checked to exist.

## Not checked

- A signed-in subscription and a real API key, end to end.
- Agents other than those five.
- Anything on the GTX 1070 reference machine.

## Decisions

- No new dependency. The Anthropic adapter is plain HTTP in the existing relay, because the
  relay keeps the provider's exact bytes as evidence.
- Alt does not install an agent whose publisher gives no checksum.
- `pc/0.9-f2-wip` is marked "paused, not gated" by its author and is not included.
