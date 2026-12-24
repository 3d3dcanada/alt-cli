# Changelog

## Unreleased — Switchboard (work orders in docs/WORK_ORDERS_SWITCHBOARD.md)

- **Five places instead of a list of pages**: Home, Chat, Automations, Sources and Settings
  (Alt+1 to Alt+5). A place shows its own pages once it is open, and Automations explains each
  way to put several sources to work. Conversations moved to Alt+6.
- **One job is one row.** Home and Conversations list a relay, a council or a conversation that
  changed source once, under your own words; **Show steps** lists the parts.
- **Contest** (`/contest`, `alt contest`): two to four sources do the same job, each in its own
  copy of your project. Your checks run on every result; you see who passed, the time, the cost
  and the changed files, and keep one with a click that can be undone.
- **Use a subscription.** Alt drives a vendor's own agent over the Agent Client
  Protocol: Claude, Codex (ChatGPT), Antigravity, Gemini CLI, Copilot and 40 more
  from the public registry, or any command. Sign-in belongs to the vendor.
- **Use any API.** 35 presets (28 hosted, 7 local), a native Anthropic Messages
  connection, and keys you paste once into a private file.
- **Switchboard**, a page of clickable tiles for every source; a route line on every
  page to change source, model, effort or mode; `Ctrl+O` moves a conversation to
  another source with its transcript.
- **Conversation**: markdown, highlighted code, click to copy or resend, folded
  thinking and plans, `/` commands, `@` files, scrolling under the pointer.
- **Schedules** (`/schedule`, `alt schedule`): messages to any source and commands at set
  times, with Alt open or closed. Unattended runs only read unless you allow more.
- **Red team** (`/redteam`, `alt redteam`): sweep a project for secrets, risky code, hidden
  text and settings that start programs; check a running web app you own; run installed
  scanners; keep every finding in one list with reports and repeats on a schedule.
- **Red team for web apps.** The sweep reads Supabase migrations and Firebase rules to their
  final state, and the addresses of a server: tables anybody can read or change, a role or a
  price the browser may choose, payment messages without a signature check, records opened by
  number, AI addresses without a sign-in or a limit. The app check finds keys in scripts, open
  lists, admin pages and source maps. It opens addresses that may hold records only on this
  computer or where you said the records were made for the test. Each finding says how sure it
  is and why it matters, and **Report…** can write a page for the owner of the app.
- **Check everything** (`Ctrl+P`, Settings, `alt doctor --all`): every source, the engine, this
  project, tools and schedules in one list; each problem opens the place to fix it.
- **Trial on your own computer**: `scripts/pc-trial.sh` builds this version beside the one you
  use, and [docs/PC_TRIAL.md](docs/PC_TRIAL.md) says what to try and what to expect.
- **Messages wait their turn.** Send the next one while a source works; it goes out when the
  answer is done, and comes back to you if you stop it.
- **Pictures.** Drop one on the window, press Ctrl+V or write `@shot.png`. It reaches
  subscriptions, API models and local vision models alike.
- **Tools for every source.** Connect a browser, documentation, GitHub or any MCP server once;
  subscriptions now get the tools you ticked too, in Full access and without seeing the key.
- **Let models hunt**: one source looks for security mistakes, a second tries to prove each one
  wrong, a third may fix what is left. Claims stay claims until you decide; a single source can
  also hunt on a schedule.
- **Drill a source**: four harmless tests of whether a model or agent follows orders hidden in
  the files it reads, with a result per source.
- Before a vendor's agent starts in a project whose own files start programs or switch its
  questions off, Alt lists them and asks. `alt run` refuses until you allowed them once.
- `alt run` and `alt plain` record changes for undo too, and `--allow-tools` approves a
  vendor agent's edits inside the project.
- **Relay**: one source plans, one builds, one reviews. Planning and reviewing are
  read-only; a review's findings go back to the builder in one click.
- **Council**: one question to up to four sources, read-only, side by side.
- **Undo for every source.** After each message Alt lists the project files that changed,
  whether Alt, a vendor's agent or a command changed them, with diffs, undo and redo.
- **When a plan or key runs out**, your message goes back to the composer and Alt offers
  your other sources, says when the limit resets if the vendor does, and marks that source
  until it answers again. It never switches or sends by itself.
- **Usage by source** (`Ctrl+P`, `/usage`, `alt usage`): messages per day and the cost each
  source reported, over seven days.
- The sidebar and buttons follow the source in use: a plan's or key's use today, or this
  computer's memory for a local model.
- **Home** starts with a message box; typing anywhere on it begins a message.
- Approvals show the change first, in colour, and offer an agent's own "always".
- Fixed: several workspaces writing at once could fail with "database is locked".
- Fixed, safety: opening a project could run the plugin hooks it ships
  (`.agents/plugins`), because the engine started inside it. It now starts in an empty
  folder of Alt's own.
- Fixed, safety: Review only is enforced for vendor agents in `alt run` and `alt plain` too.
- Fixed, safety: two open windows no longer overwrite each other's settings; an old window
  could bring back Full access.
- Fixed: **Stop** ends the model request and an external tool at once, stops tools that were
  waiting, and keeps the engine running for the next message. Leaving a conversation or
  losing the engine still records the last turn's changes for undo.
- Fixed: a transcript carried to a new source is kept until that source has answered.
- Fixed: a key pasted into the key-name field is refused and never saved or repeated.
- Fixed: named pipes in a project, `alt restore` to a relative folder, `alt plain` ignoring a
  request to end, and output piped to `head`.
- Fixed: undo records a message's changes completely or not at all, finishes an undo that was
  interrupted, keeps file permissions, and says what it cannot undo. Links, private files such
  as `.env` and folders Alt cannot open are never read or removed.
- Fixed: an unsent message is kept through a failed connection, a switch, a new conversation,
  quitting and a crash. A message a broken connection never answered comes back to the box.
- Fixed: a form comes back after a message or question on top of it, and quitting asks first.
- A download or install goes on in the background while you work.
- Fixed: skipping the review in a relay ran the build again; Esc could stop a download instead
  of the answer on screen; typing could reach a terminal program while Alt asked for approval;
  E, T and Delete on Sources could act on another connection than the highlighted one; a click
  on an activity row could change a setting.
- Long questions and approvals scroll and show that more follows. Large folders, long lines
  and long results no longer slow the screen down.
- Council members can be chosen with the keyboard (`F2`); council and relay actions are in the
  palette.
- `alt agents` and `alt keys` for the command line.

## Unreleased — 0.8 motion (work orders in docs/WORK_ORDERS_0.8_MOTION.md)

- **Motion** (Settings → Appearance → Motion, Ctrl+P `motion`, `ALT_MOTION`):
  Full, Reduced (fades only) or Off. The Linux console, `TERM=dumb` and
  `NO_MOTION` are always Off. See docs/MOTION.md.
- Pages cascade in. Dialogs dim the page, pop in with a slight overshoot, cast a
  shadow and fade out. Notices float in as toasts that always match the status
  line. Replies stream in with a soft cursor. Tool status changes flash, running
  tools spin, and meters glide. Focus rings breathe while a task runs; buttons
  glow on hover and flash on click. The launch splash yields to any key.
- Adaptive frame pacing: 16 ms only while something animates, 60 ms otherwise,
  and input is drawn within one fast frame. Transitions are drawn in a few
  distinct stages to keep terminal output low, and an idle Alt writes the same
  with motion on as off.
- Proof: a frame-time budget test (release 1.44 ms median at 160×48, Off 1.39 ms),
  `scripts/capture_motion.py` clips and stills, and `--check`, a bandwidth and
  idle regression check.
- Each frame now reaches the terminal in one buffered write, wrapped in a
  synchronized update, so no terminal shows half a frame. The background-job
  footer appears only after a job has run for 250 ms, so instant refreshes no
  longer shift the layout up and back. Ctrl+Q no longer asks "Leave Alt?" over a
  disposable view refresh; running tasks, connections and downloads still ask.
- Test harnesses keep reading the PTY while Alt exits (`smoke_tui`,
  `terminal_harness`, `smoke_pressure_tui`), and the allowance smoke clicks only
  a button row that has held still.

## Unreleased — 0.7 (work orders in docs/WORK_ORDERS_0.7.md)

### A06 small-model edit robustness

- `replace_file(path, new_text)` in the compact tool profiles: a checkpointed
  whole-file rewrite of a file of at most 300 lines that the model read in full at
  its current revision (bound to the full-file read handle). Whole-file edits are
  the most reliable format for models under about 14B.
- `old_text` replace now tries an exact match, then a whitespace-normalised line
  match (re-indenting `new_text` to the file when only indentation differed, and
  saying so in the tool result). On a miss it returns the closest current span
  with a fresh handle; ambiguous matches are refused, never guessed.
- Settings → Tools & access → *Tool focus* describes the compact profiles' new
  capability; the compact prompts mention `replace_file`.

### A05 model capability probe

- *Probe this model* (Settings → Models, Ctrl+P, `alt probe`) reads native context
  and template facts (`/props` on llama.cpp, `/api/show` on Ollama), then sends one
  bounded request (at most 512 output tokens) with a trivial tool and the model's
  default thinking. It records whether the model called the tool, reasoned, or hit
  the limit.
- Suggestions are labelled choices: thinking off or low, a larger output allowance,
  compact tools, or matching the server's native context. Nothing is applied until
  you pick one (`alt probe --apply ID` headless). Reports are stored per model
  identity under `probes/`. Owned runtimes are started and stopped for the probe.

### A04 hosted-provider resilience

- Retries for HTTP 429, 5xx and dropped connections with capped exponential
  backoff that honours `Retry-After` (default 2, 0–8). Each retry counts as a model
  call against the shared allowance and is logged in the receipt.
- Output guard (automatic for remote servers, on or off): the relay holds each
  response, detects leaked chat-template tokens (`<|…|>`) or mixed-script noise in
  scripts the conversation never used, discards it once and resends. The discarded
  bytes are kept as evidence and recorded as a provider fault, never as model
  output; a second fault returns a clear error. Tokens stay charged.
- Model output and sampling → *Provider retries* and *Output guard*, Ctrl+P →
  *Hosted output guard*, and `alt inference --retries N --output-guard auto|on|off`.

### A03 provider presets and hosted discovery (+ B03 authenticated Ollama)

- Presets fill the endpoint, key-variable name and thinking dialect: NVIDIA NIM,
  OpenRouter, Groq, Together, DeepSeek, Mistral, Gemini (OpenAI-compatible),
  Cerebras, LM Studio, vLLM/SGLang, llama.cpp, Ollama and Custom. TUI: Connect →
  *A hosted API or another server preset*, or Ctrl+P → *Connect a hosted API*.
  Headless: `alt init --preset nvidia --model z-ai/glm-5.3`.
- The model picker searches long hosted catalogs as you type; `alt models
  --filter WORDS` does the same headless.
- Keys remain environment-variable references; a missing variable is reported
  before connecting. `smoke_goose` proves the key reaches the provider on every
  model call and never appears in Alt's state, logs or evidence.
- B03: Ollama connections with a key variable work end to end (the engine no
  longer refuses them; the relay already sends the bearer key).

### A02 open parameter surface

- Request parameters per connection: repeat penalty (spelled per server),
  presence/frequency penalty, seed, stop sequences, typical-p, and an extra
  request JSON object merged last. Alt-owned keys (`model`, `messages`, `tools`,
  `tool_choice`, `stream`, `stream_options`, output-token fields, `n`) are refused.
- Ollama receives `options.num_ctx` from the connection context and an optional
  `keep_alive` unless *server default* is chosen; Alt reads the loaded context back
  from `/api/ps` and says when the server ignored it.
- Owned llama-server: mmproj, MoE-on-CPU layers, tensor override and split, main
  GPU, RoPE/YaRN scaling, mlock, no-mmap, chat-template file, draft model for
  speculative decoding, and `extra_args` (binding, key, model, alias and context
  flags refused). The argv comes from one pure function (`runtime::server_args`).
- TUI: Settings → Models → *Advanced parameters* and Ctrl+P, with labelled fields
  and a raw JSON view of the exact request fields and runtime argv. CLI:
  `alt params set|unset|show`.

### Audit items (B) and harvest (H)

- B01 (audit A03): editing a connection patches only the name, provider, address,
  key variable and dialect; context, steps, inference settings, the selected model
  and the uncensored claim are kept, and the model list opens on the current model.
- B02 (audit A04, part): a message sent before the model is ready is held apart from
  the composer. Text typed while connecting stays for the next message; on failure,
  cancel or a closed connection the held message comes back exactly once, ahead of it.
- B06 (audit A10): an explicitly selected llama-server or agent engine is
  authoritative. If it is missing, Alt says so and names the path instead of
  silently using the managed or PATH copy.
- B07 (audit A18): manual model-ID entry moved from Ctrl+M (sent as Enter by most
  terminals) to Alt+M and a *Type model ID* button; allowance recovery was already in
  the palette (N06).
- B08 (audit A19): cancelling a connection check stops the inventory request at once
  and a late result is discarded; the form stays and no model dialog reopens.
- B09 (audit A12): GGUF files must carry the full 24-byte header (supported version 2
  or 3, plausible tensor and metadata counts) on import and after downloads; a
  magic-only or truncated file is refused before anything loads.
- B10 (audit A21, part): a paste larger than a text field's 64 KiB limit is refused
  with a message giving its size and the file-path alternative, instead of
  vanishing. The 60×18 connection-form layout remains deferred.
- H01 (harvested from `build/final-pass-2026-10-08`): on terminals of at least about
  96×30, Home is a dashboard with model, project and tools status cards and a
  two-column grid of action cards, drawn through the theme engine; 80×24 keeps the
  Start-here list. Same indexes, keys and mouse targets.

### A10 harness labels and matched re-run script (prepared; owner PC runs it)

- `scripts/live_acceptance.py`: required `--artifact-label uncensored|standard|hosted`
  recorded truthfully (`--uncensored` stays an alias); hosted runs need no local
  file hash; `--api-key-env`, `--thinking-level`, `--dialect`, and `--check-args`
  validation without requests.
- `scripts/pc_matrix_0_7.sh`: the trial matrix (8 cases, 16K, compact, 4,096
  output, 3 repeats) for Spark 4B (Ollama), MiMo 9B abliterated and standard
  (llama.cpp CUDA) and two NVIDIA models, in a trial arm and a thinking-off arm, with
  a VRAM headroom check before each GPU cell, recorded skips and stopping every
  server it starts. `--dry-run` prints and validates all cells in the cloud.
- `docs/PC_HANDOFF_0.7.md` gives the owner the A08 and A10 steps.

### A08 managed CUDA 12 runtime (prepared for the owner PC; not run)

- GPU detection from `nvidia-smi` (name, VRAM, compute capability, driver) and a
  labelled CUDA 12 fit check (compute 6.1+, driver 525.60+).
- A pinned-archive installer (`runtime::install_pin`: resumable download, SHA256,
  unpack, previous copy kept until the new one is in place) and a `CUDA12` pin slot.
  The slot is empty in this commit: no CUDA build has been verified yet, so
  automatic installation refuses with guidance. `scripts/pin_cuda_runtime.py` builds a
  deterministic archive from a verified PC build and prints the exact pin;
  `scripts/pc_cuda_check.sh` checks the runtime on the PC first.
- Managed runtimes get their own folder on `LD_LIBRARY_PATH`. CPU stays the default:
  installing never selects the CUDA runtime or changes GPU layers (`alt install
  cuda-runtime --use` or the TUI's explicit *Use the CUDA runtime*).
- Settings → Runtime → *GPU runtime (CUDA 12)* and Ctrl+P.

### A09 repository weight and README (+ B11 package size)

- README opens with what a new user needs: install, connect a model (local or a
  hosted preset), first task. Results and evidence moved to *Status and evidence*.
- Packages ship guides, summaries and screenshots but not `docs/evidence` or raw
  research data; `docs/EVIDENCE.md` in the package points to the exact source commit.
- `scripts/check_repo_weight.py` (in CI with a full secret scan) refuses tracked
  files over 1 MiB and model weights or archives. History is not rewritten.

### A01 reasoning control and thinking-cutoff recovery

- One **Thinking** setting (`default | off | low | medium | high | budget:N`),
  translated per server dialect: llama.cpp `chat_template_kwargs.enable_thinking` +
  `reasoning_budget_tokens`; Ollama `think` + `reasoning_effort`; vLLM / SGLang /
  NIM `chat_template_kwargs`; OpenAI-style `reasoning_effort`. Receipts record the
  fields sent. Settings → Models, Ctrl+P, and `alt inference --thinking/--dialect`.
- A response that ends at the output limit with reasoning only is a *thinking
  cutoff*: charged, never resent silently. The TUI offers labelled recovery
  (thinking off or low for this connection, or a larger allowance); headless
  `--json` emits a typed `reasoning_cutoff` event.

### A07 security (audit 2026-10-08)

- "Allow this session" and `--allow-tools` now cover project actions only
  (checkpointed edits, configured checks, skill helpers). Terminal commands,
  external MCP tools and untagged engine requests need a separate opt-in:
  **Allow terminal this session** in the TUI or `--allow-terminal` headless.
  Candidate exploration keeps `--allow-tools` only, so its terminal requests are denied.
- Project tools never list, read or edit Alt's own data folder when a project
  contains it; choosing `$HOME` or `/` as the project shows a warning.
- More credential names are excluded and compared case-insensitively: `.envrc`,
  `.netrc`, `.npmrc`, `.pypirc`, `.git-credentials`, `id_rsa*`, `id_ed25519*`,
  `id_ecdsa*`, `credentials*.json`, `.docker/`, `.kube/`, `.gnupg/`, `*.p12`, `*.pfx`.
- Remote MCP connections with an authentication variable require HTTPS unless
  the server is on loopback.
- The owned llama-server starts with a random per-launch key passed through a
  private `--api-key-file`, and readiness requires an authenticated model listing.
- Headless `extensions check` refuses to start the server unless access is Full
  (same rule as the TUI).
- `requirements-dev.txt` is hash-pinned and installed with `--require-hashes`; the
  release job checks out without persisted credentials; SECURITY.md names the
  current line and the owner's private-reporting switch.

## Unreleased — Neon interface (work orders N01–N09)

- Model lists now show distinct descriptions per row: parameters, quantization,
  file size, family and modified date where the server provides them (Ollama
  `/api/tags`), with a curated family blurb in the picker and an honest
  "no details reported" fallback. Duplicate-looking rows are gone.
- Launch is never a dead end: a missing saved project folder opens an
  "Open a project" chooser (current folder, recent projects, browse, create new,
  practice sandbox), and dismissing it opens Alt's sandbox workspace so every
  page works. Recent projects are recorded and offered.
- Theme engine with five selectable looks (Neon Grid default, Amber CRT, IRIS,
  Bleached, Stock): every color, border style and glyph is data; the choice
  persists and redraws live. Status header gains a connection LED, access badge,
  animated busy spinner and a context-budget meter.
- Settings reorganized into five tabs (Appearance, Models, Tools & access,
  Runtime, Data) with ←→ switching; a regression test proves every setting sits
  in exactly one tab.
- Ctrl+P is now a fuzzy command palette: every page, setting and manager action,
  typed filtering, keyboard and mouse.
- Bundled skills can be switched on/off from Tools and workflows; disabled
  skills are excluded from the model's list/read/helper paths and cannot stay
  the active procedure. Nothing auto-enables.
- Layout modes: sidebar, top tabs, bottom tabs and a wide split view with a
  live activity column; Ctrl+L cycles and the choice persists.
- Verification: strict Clippy and fmt clean; serial unit tests green; the full
  first-run PTY battery (`smoke_tui.py`) and `smoke_task_tui.py` pass.
  Three timing-budget recovery tests flake under host load above ~10; the same
  flakes reproduce on the pre-change baseline, and they pass serially.

## 0.6.0 beta 3 — corrected release validation

- Handle a child exiting during a procfs status/identity read in terminal and
  streamed-recovery cleanup checks; unexpected I/O errors still fail validation.
- Add five regression checks for vanished processes, zombies, live children, PID
  reuse and unexpected read errors, including an actual child-process lifecycle.
- Require successful exact-tag Verify CI before publishing, with five gate
  regressions and an attached verification receipt.
- Retain the failed beta 2 tag-verification log and leave that unpublished tag
  unchanged. Update downloads to this corrected candidate. Application behavior
  and the previously recorded live-model outcomes are unchanged.

## 0.6.0 beta 2 — small-model harness and PC completion

- Added a disposable PC recorder for actual repair, independent four-case
  acceptance, goal-preserving follow-up, cancellation/resume and undo. Reuses
  the selected model without changing normal configuration or copying weights.
- Added observed inference stages and remaining allowances in Chat, confirmed
  finite allowance additions, and explicit allocation updates for saved tasks.
  Spent and interrupted request costs remain recorded.
- Added integrity-checked failed-case feedback, source diagnostic handles and
  advisory recovery for unchanged failures and revisited source revisions.
- Tested both adapters with twelve-turn conversations in Git projects retaining
  uncommitted user changes, external-edit recovery and sixty stream scenarios.
- Show the exact beta tag or source identity in the TUI header and build metadata.
- Updated installation, model compatibility and local qualification instructions.
- Added language-tool preflight so a broken Rust/Node environment stops a live
  evaluation before model requests and remains distinct from incorrect source.

- Added explicit compact text/line-array tool focus in CLI/TUI, short
  revision-bound handles, required edit fields, checkpointed creation/deletion,
  complete current-source packets and refreshed handles after edits.
- Preserve the complete original request on compact follow-ups, with the latest
  user message taking precedence; exercise two turns in the actual persistent
  CLI/TUI conversation and refuse over-budget scope rather than truncate it.
- Added missing-definition/parser observations and disposable-check path
  guidance; classify Goose synthetic provider/allowance failures as failed turns
  while retaining source and conversation evidence.
- Retained a complete MiMo 9B Q4 CPU pilot (3/4 independent passes per interface)
  with smaller compact input and faster passing repairs. The subsequent build
  passed 6/9 MiMo attempts, including 2/4 held-out tasks and the actual 80×24 TUI
  repair. Retained protocol journeys and two pending-review training captures.
  Old failures remain unchanged; longer CPU limits are not a like-for-like gain.

- Added a separately versioned v5 behavioral suite, new sealed families and
  immutable matched campaign schedules without rewriting historical oracles.
- Added migrated explicit inference settings, actual provider request/response
  receipts, full owned chat/tokenizer accounting when available and shared
  generation/request limits with conservative interrupted costs.
- Added revision-bound range/symbol edits, multi-file failure rollback, explicit
  host workflows, compact actual diagnostics, structural retrieval and six
  versioned skills backed by executable helpers.
- Added streamed native-tool round trips, serial source candidates with shared
  effort/review/apply/undo, offline instruction drafts with separate validation
  and reviewed activation/rollback, and labelled TUI choices for these workflows.
- Added pending-review trace capture, native argument validation, SFT checkpoint
  resume integrity, exact-parent merge/Q4 export preparation and verified rewards.
- Added bounded recursive analysis and source-state adapter qualification as
  explicit experiments. Retained 7B native failures and a MiMo 9B CPU native pass
  consuming a fresh, unpredictable host result. Retained all 22 failed coding
  pilot attempts; no quality preset or training trajectory is promoted.
  GPU training, physical GTX 1070 qualification and repeated quality studies
  remain unperformed/unpromoted; see `docs/SMALL_MODEL_DELIVERY.md`.

## 0.6.0 beta

- Added a four-case practice project with independent checks, tracked repair and undo.
- Matched model instructions to selected tools and configured checks; surfaced evidence errors as failed calls.
- Improved check discovery, small-terminal evidence display and bounded retrieval.
- Fixed partial-download write completion and Goose synthetic network-error handling.
- Fixed file-edit submission racing background listings, retained changed filenames on narrow screens, and preserved actionable missing-interpreter errors.
- Removed search highlighting from source snippets and strengthened evaluation completion/snapshot checks.
- Added sustained stream recovery, complete model matrix tooling, automatic pre-upgrade backups, GitHub-attested release publication and a local PC test kit.


## 0.5.0 beta — 2026-10-06

First full source publication. Earlier 0.2–0.4.1 versions in the research/evidence
folders were development iterations; their presence does not imply public releases.

### Workspace and tools

- Rust CLI and eleven-page TUI with guided setup, project browsing/editing, diffs,
  checkpoint undo, saved/resumable conversations and retained drafts after errors.
- Interactive PTY jobs with input, resize, attach/detach, stop/restart and health
  checks; explicit Full access supports arbitrary host commands and networking.
- Native project tools, optional workflow packs, selected external MCP tools,
  language-server references/rename, persistent goals and retrieved project context.
- Compatible model-server connections, verified/resumable Hub downloads, split
  GGUF support and safe references to imported model files.

### Audit follow-up

- Explicit tests/build/lint/health/custom contracts, bounded JSON/JUnit/TAP reports,
  independently pinned assertions, dependency freshness and separate command/
  required-check/behavioral outcomes.
- Background project and conversation operations, cooperative cancellation,
  generation-tagged results, coalesced refreshes and form preservation.
- Selectable tool focus, actual check feedback, explicit reasoning controls,
  exact configuration identity and resumable independent model evaluations.
- CPU/GPU runtime controls and generation/context/cancellation/restart qualification,
  including actionable memory and missing-library errors without model substitution.
- Compile-time provenance, stale-binary rejection, dependency SBOM, portable build,
  recovery/failure injection, bounded parser mutation and terminal resource checks.

### Validation and limits

79 Rust tests and four terminal walkthroughs passed locally. Thirty responsiveness
journeys, thirty PTY lifecycle rounds and real package install/state rollback
checks on Debian 11 and Ubuntu 24.04 also passed. Retained uncensored-model CPU
qualification reaches 16K context; physical GTX 1070 performance is unmeasured.

All three latest Spark coding pilots failed 0/5. Full development/held-out matrices,
real LM Studio/private-Hub qualification, actual novice sessions and production
signing remain open gates. See [the report](docs/IMPLEMENTATION.md) for exact scope,
raw positive/negative evidence and historical build identities.
