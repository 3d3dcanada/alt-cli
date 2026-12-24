# Sources

A source is anything that can answer: a plan you pay for, an API key, or a model on
your computer. The **Sources** page (Alt+4) shows them as tiles. Click one, or use the
arrow keys and Enter. `/` searches; `[` and `]` change group.

## A subscription

Alt starts an agent program and talks to it over the
[Agent Client Protocol](https://agentclientprotocol.com). That program does the
sign-in, keeps the credential and sends the requests. Alt never asks for, reads or
stores your password or token.

Who made the program depends on the source. Some come from the company that sells the
plan. The ones for Claude and Codex are adapters made by the Agent Client Protocol group
around those companies' own tools. The exact command Alt shows you names the package.

1. Open **Sources → Subscriptions** and choose one. Alt shows the exact command first.
2. Choose **Use my own account**.
3. Send a message. If the agent needs a sign-in, Alt offers the methods it reported and
   hands it the terminal. Your message is kept, unsent, until you send it.

How an agent is started depends on what its publisher provides:

| Tile says | Meaning |
|---|---|
| installed on this computer | the program is already on your `PATH` |
| runs through npx / uvx | started at the version pinned in the list; needs Node or uv |
| click to install | a release with a published SHA-256; Alt checks it before use |
| install it from its publisher | no checksum is published, so Alt will not download it |

**Update agent list** fetches the current public registry. **Add a command** accepts any
other program that speaks the protocol.

**What it bills.** Alt removes known key variables (for example `ANTHROPIC_API_KEY`) from
the agent's environment, because some agents would silently bill the key instead of your
plan. Choose **Use an API key instead** if that is what you want.

**What it can do.** These agents bring their own tools and run with your account's
permissions. This differs from models Alt drives itself:

| | Alt's own engine | A vendor's agent |
|---|---|---|
| Review only | Alt's tools cannot write | the agent's read-only mode; Alt also refuses other requests |
| Guided changes | reviewed edits, isolated checks | the agent's ask-first mode; Alt shows each request it makes |
| Full access | your permissions | the agent's own default |
| Undo and checkpoints | yes | yes, per message, for text files in the project |
| Allowances, thinking recovery, benchmarks | yes | no |

Undo here means: Alt compares the project before and after each message, whichever source
or command changed it, and lists the files under the answer. Click one for its diff, or
undo and redo the whole message. Edits you make yourself while it works are listed too. If a file changed since, nothing is touched. Not covered:
files outside the project, files over 1 MiB or not text (listed, not restorable), ignored
folders such as `.git` and `node_modules`, credential files, and projects of more than 4,096 files.

Alt relies on an agent to ask before acting. An agent that does not ask is not contained
by Alt.

## An API key

Choose a service, paste the key, pick a model. The key is saved in `keys.toml` in Alt's
data folder, readable only by your account. It is never drawn on screen, logged, exported
or included in a backup. An exported variable of the same name is used first.

`alt keys` lists saved names. `alt keys remove NAME` deletes one.

The Claude API is used natively (Messages API), with caching and adaptive thinking.
Everything else uses the OpenAI-compatible format. A service that is not listed works
through **Ctrl+P → Connect a model → Another compatible API**.

## This computer

Ollama, LM Studio, llama.cpp, vLLM, SGLang and similar, or a GGUF file Alt runs itself.

## Switching

The line at the top of each page reads project ━ source ━ model ━ effort ━ mode. Click a
part to change it, or type `/source`, `/model`, `/effort` or `/mode`. **Ctrl+O** switches
source. The transcript goes with your next message, so the new source receives what was
said before. Nothing is sent until you send it, and Alt never switches by itself.

**When a source runs out** (a plan's usage limit, a key's credit or a rate limit), your
unanswered message returns to the composer and Alt lists your other sources. Pick one and
the conversation continues there. Alt never switches or sends on its own. It recognises
the usual wordings; a notice it does not recognise shows as an ordinary error or answer.

## Messages, pictures and tools

**Keep typing.** A message you send while a source works waits its turn and goes out when the
answer is done. Click it to take it back. Esc stops the answer and gives you the waiting
message back instead of sending it.

![A message in line](screenshots/switchboard/waiting-120x40.png)

**Show it something.** Drop a picture on the window, press `Ctrl+V` for one you copied, or name
one with `@shot.png` (`@"with spaces.png"`). PNG, JPEG, GIF and WebP work, up to 5 MB together.
Every source that takes pictures gets the picture itself. For API and local models Alt puts it
into the request on its way out, so it works for models Alt has never heard of; whether the
model can see is up to the model, and its error is shown if not. `Ctrl+V` needs `wl-paste`
(Wayland), `xclip` (X11) or `pngpaste` (macOS). Only what you write yourself sends a picture: a
name in a model's answer or in a security claim stays a name. Pasted pictures are kept in Alt's
data folder, not in backups; "Clean old reports and finished jobs" removes old ones.

**Share your tools.** `Ctrl+P`, "Tools for every source…" connects a program that speaks MCP once:
a web browser, current library documentation, web pages, GitHub or any other. Check it, tick
the tools you want, and every source gets exactly those. These programs run with your
permissions, so they are offered only with **Full access**. A subscription's agent starts Alt
instead of the program: it sees only the ticked tools and never the key, which you save with
`alt keys set NAME`. A program's own word that a tool is harmless is not passed on, because an
agent may decide by it not to ask you. For your API and local models Alt asks before each call; a subscription's
agent asks by its own rules.

## Usage

**Ctrl+P → Usage by source**, `/usage`, a click on the sidebar's lower corner, or
`alt usage`. Alt counts the messages it sent to each source over seven days, council and
relay included, and adds the cost the source reported. On a subscription that cost is
usually an estimate, not a charge, and use outside Alt is not included.

## Relay

**Automations → Relay**, `Ctrl+P` or `/relay`. Say what you want, choose who
plans, who builds and who reviews, and press Enter. Plan and Review can be skipped, and one
source may take several steps.

- Each step starts a fresh conversation that carries the transcript so far, including which
  files changed.
- Planning and reviewing connect as Review only. Building uses your project's access mode,
  asks as usual, and can be undone.
- A step that fails, needs a sign-in or hits a limit pauses the relay. Give it to another
  source or run it again. Esc stops the step.
- At the end, one click has the builder fix what the review found and reviews again. The
  verdict is the reviewer's opinion; your project's checks are the evidence.

Every step counts against its own source's plan or key.

## Council

**Council** sends one question to up to four sources and shows the answers side by side.
Members are read-only. Continue with one answer, copy it, or let one source merge them.
Each member counts against its own plan or key.
