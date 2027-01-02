# Relay

[![ci](https://github.com/instilled/relay/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/instilled/relay/actions/workflows/ci.yml?query=branch%3Amain)

Relay is `claude agents` for every harness: one list of your agent sessions (Claude, Codex,
Antigravity and the like) and your shells, in the terminal you already use. Enter attaches. Answer
an agent's reply or review its plan by noting the very lines you mean, file work under topics, and
let agents message each other. No daemon, no model calls; macOS and Linux.

![Relay: Claude, Codex, Antigravity and shells in one list; typing starts a Codex thread, space peeks, enter attaches to the Claude that needs you and ctrl+\ comes back, the shells and hidden toggles, grouped by state](docs/img/demo.gif)

<sub>Typing a prompt starts an agent; `space` peeks; `enter` attaches, `ctrl+\` comes back and
leaves it running; `ctrl+l` / `ctrl+o` toggle shells and hidden rows; `ctrl+s` groups by
state.</sub>

## Why Relay

- **Your shell at your fingertips.** Agents and shells on one list, in the terminal you already
  use. Type a prompt to start an agent, `! make test` for a shell, `enter` to get into either. No
  new terminal, no panes, no multiplexer.
- **Your harnesses, one way in.** Relay doesn't replace Claude Code, Codex or Antigravity: it uses each
  one's own background sessions, CLI and hooks. What it unifies is the interface: start any of them
  the same way, see which are running and which need you, attach to any.
- **Answer a reply where it says it.** `ctrl+g` opens an agent's last reply in a reader: pick a
  passage, write a note, and `s` puts the quotes and your notes in its prompt (or, from the list,
  mails them). `space` peeks at a session and typing there answers it without attaching. Claude,
  Codex and Antigravity alike.
- **Review the plan, not a wall of text.** The specs and plans a session writes show on its row
  until you read them; `ctrl+]` opens the newest in the reader, where you note paragraph by
  paragraph and send the notes back to the session that wrote it, or to any other.
- **Topics across projects.** `topic:billing` on the line files what it starts; `/topic` files what
  is running. Group the list by topic with `ctrl+s`, find by `topic:` with `ctrl+f`, and see each
  session's topic in its colour beside its PR.
- **A to-do list that knows where each one came from.** `/todo tomorrow 9am merge it` on a session
  keeps it with that session and its project. When it is due, the session's row, the header and the
  footer say so, even if you had hidden it; `/todo` lists them all. Agents can keep it for you too.
- **Agents talk across harnesses.** A small MCP server (`who`, `send`, `inbox`) lets a Claude ask a
  Codex to review its diff and get the answer back.
- **Nothing leaves your machine.** No account, no server, no daemon, no telemetry, and Relay calls
  no model. It runs your harnesses on your machine and reads what they already keep there; they
  talk to their models as they always do. `gh` is optional: signed in, projects and
  sessions show their open PR and its build, and `/report` can post an issue, only on your yes;
  without it, neither asks anything. The one
  thing Relay asks of the network itself: once a day, while the list runs, GitHub's latest release
  of Relay ([Update](#update)); `"update": "off"` in `config.json`'s `setup` stops it.

For one person running several agents at once, in more than one harness, who wants to see which
need them and get back into any of them. Not an orchestrator: no flows, schedules or summaries; a
to-do reminds you, it runs nothing.

## Install

On macOS (Apple silicon or Intel) or Linux (x86_64 or arm64), no Rust needed:

```sh
curl -fsSL https://github.com/instilled/relay/releases/latest/download/install.sh | sh
rl
```

It downloads `rl` and `rl-session` for your machine, checks their sha256 and puts both in
`~/.local/bin`. It warns when that folder isn't on your `PATH`, or when another `rl` comes first.
`--bin-dir DIR` (or `RELAY_BIN_DIR`) installs elsewhere, `--version 2026.11170930-a1b2c3d4e` (or
`RELAY_VERSION`) a given release; pass them as `sh -s -- --bin-dir DIR`. It keeps itself up to
date: see [Update](#update). Everything Relay keeps is in `~/.relay` (`RELAY_HOME` moves it). `rl --version` names
the release and commit; put it in bug reports. To take it out again, see [Uninstall](#uninstall).

The Linux binaries are static (musl), so any distribution runs them. The macOS ones are signed
ad hoc, not notarized: installed this way macOS doesn't ask. Downloaded from the releases page in a
browser instead, macOS says it can't verify them; `xattr -d com.apple.quarantine rl rl-session`
lets them run.

### Update

`rl setup` asks once: **keep Relay up to date automatically?** (yes unless you say no). On yes,
once a day while the list runs, Relay asks GitHub for its latest release and installs it as the
install line does: next to the running `rl`, which keeps its file until you `/restart`; agents'
Relay servers move to the new build on their own. The footer then says `updated to relay … ·
/whatsnew`, and `/whatsnew` opens what the release brought in the reader.

On no, the footer only says `relay … is out · /update`, and `/update` installs it. `rl update`
installs the latest from the shell; `rl update --check` only says whether one is out. Change your
answer in `config.json`'s `setup.update`: `auto`, `notify` or `off` (`off` never asks GitHub). An
install from before this asked nothing and behaves as `notify`. A build from a clone never updates
itself: `git pull` and `scripts/install`.

### From a clone

To hack on Relay, or on a machine without a release, build it: you need Rust (1.96 or newer, from
[rustup.rs](https://rustup.rs)), `git` and a C linker (on macOS: `xcode-select --install`).

```sh
git clone https://github.com/instilled/relay && cd relay
scripts/install
rl
```

`scripts/install` checks for those, builds once and links `rl` into `~/.local/bin`; it is safe to
run again, and takes `--bin-dir DIR` too. `RELAY_DEV_PROFILE=release` builds and runs release
binaries (keep it set where you run `rl`). `rl` runs from your clone and rebuilds itself when the
source changes, so **update** with `git pull`.

**After a rebuild or an update** there is nothing to kill. Each agent's `rl mcp` notices the new
`rl` between two requests and carries on in it, so the agents keep their Relay tools (who, send,
inbox, …) without a restart. The list says `rl was rebuilt · /restart` in its footer, and
`/restart` runs the new build in place, keeping your row, view and search. Held sessions keep
running on the `rl-session` they started with, and the new list attaches to them as before.

**Releasing:** `gh workflow run release` on main. A release is its minute (UTC) and commit: `rl --version`
says `2026.11170930-a1b2c3d4e`, which is also its tag (`dev-…` for a build of your own). The workflow
builds the four targets with `scripts/package` and opens a draft release with the tarballs, their
sha256 and `install.sh` (`scripts/install-release`); publish the draft once it looks right.

## Setup

The first `rl` walks you through setting Relay up for the harnesses it finds: their hooks, and the
`relay` MCP server for messaging. It is three screens. **Set up** is one checklist: each harness's
changes, then `ctrl+g annotate` and `Update automatically`, with the details of the row under the
cursor below it; `space` (or a click) ticks, `↑↓` moves, `enter` applies, `tab` (or `y`) sets everything up,
`q` quits. **Setting up** shows each change as it is made, then what Relay can't do for you.
**You're set** shows the keys and how agents message each other. `rl setup` or `/setup` in the list
runs the same walk any time.

![rl setup: the harnesses found and the checklist of what it will change](docs/img/setup-found.svg)

Every change has a tick box; one you untick is remembered as declined and not asked for again. What
setup does:

- adds Relay's hook to each harness's user-level settings (Codex asks you to trust it once in
  `/hooks`; Claude may ask you to review it there). Antigravity has no hooks yet.
- registers `rl mcp --harness <name>` as an MCP server named `relay` (Claude's through `claude mcp
  add --scope user`, Antigravity's through `agy mcp add`, so those CLIs must be on `PATH`).
- on a row of its own (off until you tick it), turns on `ctrl+g` annotate (below): Claude's `env.VISUAL` in
  `~/.claude/settings.json` (a `VISUAL` you had is kept and put back; without one, your shell's `$VISUAL`, else
  `$EDITOR`, is kept as `setup.editor_found` for `rl edit` to open other files in, and never written back), and
  Codex's and agy's editor variable in the terminals Relay starts or attaches. Undo it by unticking the row in `rl setup`, or with `rl setup --remove`.
- writes `config.schema.json` and `config.md` beside `config.json` (the list rewrites them when
  missing or stale): put `"$schema": "./config.schema.json"` in your config for an editor to check
  it; `config.md` is the guide an agent reads to change your config for you (`/config` below).
  Relay writes nothing into your agents' own skills or instructions for this.

`rl setup --harness H` writes `config.json` only when something in it changed (annotate turned on, the editor it replaced). `rl setup --remove` declines nothing by itself: it only keeps a `<harness>/annotate` already in `declined`, as it does hooks and the MCP entry, so a later `rl setup --yes` leaves annotate off only if you had declined it; say Yes to it in the wizard to opt in again.

While a harness on `PATH` needs setting up (installed later, or `rl` moved), the list's footer says
`setup needed: codex · /setup`. Without a terminal, or for scripts:

```sh
rl setup --yes      # set everything up (but what you declined), plain lines
rl setup --check    # change nothing; say what would change, exit 1 if anything
rl setup --remove   # take the hooks, the server and the annotate editor out again (--harness H limits any of these)
```

## Uninstall

1. Close what Relay holds: `rl ls` lists it, `rl stop <name>` closes one. Claude's and Codex's own
   sessions are theirs and go on as before.
2. Take Relay out of your agents' settings, while `rl` is still there:

   ```sh
   rl setup --remove
   ```

   This removes Relay's hooks and its `relay` MCP server, takes Relay's `rl edit` out of Claude's
   `env.VISUAL` (putting back the `VISUAL` you had there, if any) and deletes `~/.relay/replies/`.
3. Remove `rl` and `rl-session`:

   ```sh
   curl -fsSL https://github.com/instilled/relay/releases/latest/download/install.sh | sh -s -- --uninstall
   ```

   From a clone: `scripts/install --uninstall`, then delete the clone.
4. Remove what Relay kept (sessions' state, mail, your list settings): `rm -rf ~/.relay`.

## The list

`rl` opens the list. Rows are agents and shells under their project (a folder you named, else its
git checkout, worktrees under their main one), grouped by state (Needs input, Working, Done), or
grouped by topic (each topic's header in its colour, `no topic` last). By project or by state, a
session's topic stands on its row in the topic's colour, before its pull request's `#N`.
Claude's background sessions and Codex's threads are on it as their own tools show them, and
agents in other terminals are on it through their hooks (a Claude open in another terminal by the
name Claude gives it). `/project <folder>` adds a project with nothing running in it yet; the
cursor lands on it, so typing starts something there.

With [`gh`](https://cli.github.com) signed in, a session in a git worktree of its own wears the open
pull request of the branch checked out there, whichever harness it is, and a project's header wears
its main checkout's: `#103` green when open, quiet when a draft, then its build, `✓` passed, `✗`
failed, `◐` running. Sessions that share the main checkout leave it to the header, but for one a
Claude session says it opened (purple once merged, red once closed). While the list is open Relay
asks GitHub every 5 minutes, every 30 seconds while a build runs, and right after you push; closed,
it asks nothing. `↓✗` beside it says the build of a pull request below it in its stack failed;
the peek (`space`) shows the whole stack. `"badges": []` in `config.json` turns it off.

`enter` attaches; `ctrl+\` detaches and leaves it running (from a Claude or Codex session of their
own, their own detach or quit brings you back). A session Relay holds lives in a small process of
its own (`rl-session`), so closing the terminal or the laptop costs nothing.

`space` peeks without attaching: a pane under the list shows what the session under the cursor is
doing (Claude's `claude logs`, a Codex thread's last turns, a held session's screen) and follows the
cursor as you move. The pane sits in a box whose border takes the session's state colour, and its
text is at full brightness. `pgup` and `pgdn` scroll it while it is open; another session starts at
the bottom. `space` shuts it.

Where the session's branch has an open pull request, the peek starts with it and the stack it is in:
the pull requests its base leads down to and those on top of it, the lowest first, each with its
build, its title, the agents on its branch, and which check failed or how many still run. `▸` is the
session's own; only where two stand on the same one are they indented. A stack is read from the
branches alone, so it doesn't matter what made it; pull requests from forks are in none.

While it is open on an agent session the box runs down around the prompt line, and typing goes
there. `enter` mails the line to the session, as `ctrl+g`'s notes go (nothing is typed into its
screen), and the footer says how it went; a reply that fails to send comes back to the line.
`enter` on an empty line attaches. `esc` clears the line if it has text, and closes the peek if it
has none. A `/command` still runs as a command. A shell takes no reply: typing starts something, as
ever. A session waiting on a permission prompt is not mailed; the box says to attach (`enter` on an
empty line) to approve. The box's bottom edge lists the keys for what `enter` will do.

`/open docs/plan.md` reads a markdown file full screen; `c` notes a block, `s` mails the notes to a session (`t` picks which).
Markdown a session wrote shows on its row as `▤ plan.md · read me` until you read it (`reader.ignore` leaves out what you never want to read: by default hidden top folders and changelogs; `reader.groups` sorts the rest into named groups, `[{"name": "plans", "match": ["^docs/plans/"]}]`, shown as tabs in the `ctrl+]` picker (`tab` switches) and before the file's name on the row, and a `"quiet": true` group's files never count as waiting on you); `ctrl+]` is the one key to read what a session wrote, on its row or attached: the picker over its project, its default plan (the newest it wrote that you haven't read, else the newest it wrote) at the top under the cursor, so one `enter` reads it; `/open` alone opens the same picker.

In the reader, `j`/`k` scroll and `]`/`[` go by heading (`o` outlines, `/` finds). `↑↓` (or `ctrl+j`/`ctrl+k`) pick a paragraph and move by one, going on from the paragraph you last noted and rolling over at either end; `j`/`k` then stretch the pick. `c` notes it, or edits its note if it has one; `x` deletes the note. A long note wraps as you write it.

With annotate on (its row in `rl setup`), `ctrl+g` in a Claude, Codex or agy session opens the session's last reply in the reader: `v` or drag picks a passage, `c` writes a note, `s` puts `> quote` and your notes in the prompt (not sent), `q` leaves the prompt as it was. A note already put in the prompt that you change or delete in the reader is rewritten or taken out there too; one you took out of the prompt by hand is a draft again at the next `ctrl+g`, so `s` puts it back. ctrl+g opens your own editor until a turn has ended in that session, or when Relay's hooks aren't from this `rl`; run `rl setup` again after moving or updating `rl`. `rl doctor` says whether annotate is on and, if so, which harness's hooks or editor still need `rl setup`. A session its harness put to sleep keeps its last reply: it is there when you attach again, up to 30 days after it was written. Replies are kept only while annotate is on; the copy the reader opens goes a week after you last opened it or its notes.

For Codex, press `enter` on the thread in Relay so `ctrl+g` knows which thread to read. If you started bare `codex` or switched threads inside Codex, return to the list and attach to the thread you want. After upgrading, finish one turn with the updated hooks to save a reply for that thread.

Feels slow? `RL_TRACE=1 rl` writes how long each step took (start, key → frame, attach, return, the `ctrl+]` picker's files) to
`~/.relay/trace.log`.

**Start by typing.** The line at the bottom starts things in the project of the row under the cursor
(its root, not a session's own worktree):

![Typing a prompt on the command line: agent · codex](docs/img/command-line.svg)

- `claude fix the login`, `codex …`, `agy …` (`gemini` and `antigravity` also start `agy`): that
  agent, the rest of the line its first prompt. Claude starts in its own background (`claude --bg`),
  Codex on its app-server daemon, the others in a session Relay holds.
- `! make test`: a shell command, in a shell Relay holds that stays a shell when it's done.
- `/name`: a command (below).
- anything else starts the default (`/default`): a shell command, or the whole line as a prompt to
  the agent you made the default.

The right end of the line says what it will start (`agent · claude`, `shell`, `command · pin`, or
`agy not found`). `tab` completes harnesses, programs, paths and commands. A prompt can have
several lines, and a paste keeps its newlines.

A `topic:<name>` word anywhere on the line files what it starts under that topic, and is not part of
the prompt or the shell command (`claude fix the invoices topic:billing`). In the topic view, a line
typed on a topic's header or on a row in it starts in that topic; on `no topic`, in none. A
`topic:` word wins over the view. The right end says where it goes (`agent · claude · in
billing`). A `/` command keeps its `topic:` words as typed. A session that begins here in the
terminal, with no id yet (a bare `codex`), is not filed: `/topic` files it once it is listed.

### Keys

`ctrl+h` (or `f1`) shows them all as a grid under the command line. Every letter types; the list's
own keys are ctrl keys, the arrows, `enter` and `space`.

![Every key, as a grid under the command line](docs/img/help.svg)

| key | does |
| --- | --- |
| `enter` | attach; with text typed, start it |
| `space` | peek at the session under the cursor without attaching; again, or `esc`, shuts it. While it is open, typing is a reply: `enter` mails it, on an empty line attaches |
| `pgup` `pgdn` | in a peek, scroll it |
| `ctrl+n` | go to the next session that needs you, round the list; where none does, it says so |
| `ctrl+\` | detach, back to the list |
| `shift+enter` `alt+enter` `ctrl+j` | a new line in what is typed (`ctrl+j` for terminals that send `shift+enter` as `enter`; on an empty line it moves) |
| `tab` | complete; again cycles |
| `esc` | clear the line |
| `↑↓` `ctrl+j` `ctrl+k` | move |
| `pgup` `pgdn` `home` `end` | page |
| `shift+↑↓` | reorder |
| `ctrl+f` | find; `topic:billing` narrows to a topic (`tab` completes it), as `in:`, `is:`, `kind:` and `on:` do to a project, state, kind and branch |
| `ctrl+r` | rename: the name stands selected, type over it or edit it; `enter` keeps, `esc` cancels |
| `ctrl+t` | pin |
| `ctrl+g` | answer the row's last reply: it opens in the reader, and `s` sends your notes on it to the session as a message (nothing is typed into its prompt). Needs annotate on (`rl setup`); otherwise, or before a turn has ended, it says why |
| `ctrl+x ctrl+x` | on a session: `s` stop (while it runs) or `r` remove for good (in a [merged worktree](#clean-up-merged-worktrees), asks about that too); on anything else, hide (or bring back) |
| `ctrl+a` `ctrl+l` `ctrl+o` | show agents, shells, hidden (`ctrl+a` goes to the start of a line with text instead, as in a shell). Hidden rows stay off the list until `ctrl+o`, even when one needs you: the header counts those (`◌ hidden 2`), and shown, a hidden row or project says `◌ hidden` |
| `ctrl+s` | group by project, by state or by topic, in turn |
| `ctrl+h` `f1` | the keys |
| `ctrl+c ctrl+c` | quit |

The wheel and clicks move the cursor; hold shift (option on macOS) to select text.

**Stop and remove** do what each harness has for them:

| harness | stop | remove |
| --- | --- | --- |
| Claude | `claude stop <id>`; `claude attach` opens it again | `claude rm <id>`, with its worktree when that is safe |
| Codex | interrupts the running turn; the thread stays | deletes the thread on the daemon |
| held (shells, Antigravity, …) | closes it; the row stays, ended | stops it if need be, removes it |

Where the harness refuses (`claude rm` with unpushed commits), what it said is shown and the row
stays. Relay never passes `--discard-unpushed` or `--force-remove-worktree`.

### Clean up merged worktrees

A worktree that is done with says `#103 /clean` on its sessions' rows, and its project's header counts
them (`3 worktrees · 1 merged /clean`), those with no session left too. `/clean` on the session, or on
the header, says what it will stop and delete, then does it: `y` hides the sessions there, `r` deletes
them for good. `ctrl+x` twice, then `r`, on a session in such a worktree asks the same.

- **Done with** means nothing is uncommitted and *every* branch worked on there is merged: a merged pull
  request has the very commit the branch is on (squashed or rebased is fine), or the default branch has
  it. With one left, `/clean` says which (`feat2 is not merged`) and leaves it all alone.
- **It stops** the sessions in the worktree, then what listens on a port from a folder in it, as
  `lsof` says (`node :3000`). Watchers with no port, your editors and shells, and containers are left alone.
- **It deletes** the worktree and the branches those pull requests merged. What git ignores there
  (`.env`) is in no commit and goes for good, so it is named first.
- **The sessions** go last, once the worktree is gone. On `y` they are hidden (`ctrl+o` shows them; their
  conversations are kept). On `r` each is [removed](#keys) by its harness; one it refuses to remove is
  hidden, and what it said is shown. `/rm` removes only the session, and leaves the worktree to its harness.

It refuses while a session there is working or open in another terminal, or another worktree is inside it, and never forces git: a
worktree you locked stays. It needs [`gh`](https://cli.github.com) signed in to know of pull requests.

### Commands

Typed on the line, run on the row under the cursor. One that doesn't apply says why and changes
nothing. Typing `/` lists them by the line, narrowing as you type (aliases too); the one `tab` would
complete to is lit, `↑↓` still pick the row, and the list goes once an argument begins.

| command | does |
| --- | --- |
| `/colour [name\|#rrggbb\|none]` (`/color`) | your colour for the row (a colour the harness set wins on screen); alone, the next colour of the palette, each `/colour` once; on a topic's header (topic view), the topic's colour |
| `/topic [name]` | file the session under a topic (one word; `tab` completes the ones there); with no name, take it out of its topic. `shift+↑↓` on a topic's header moves it among the topics |
| `/todo [when] <what>` | put it on your [to-do list](#to-dos), from the session or project under the cursor; alone, the list of them |
| `/rename [name]` | rename the row or project; with no name, as `ctrl+r` |
| `/pin` | pin or unpin |
| `/hide` | hide the row or project, or bring it back; an empty project you added comes off the list |
| `/project <folder>` | add a project (`tab` completes the folder; kept in `list.projects`) |
| `/stop` | stop a live session at once, no question |
| `/rm` | remove the session for good, asked first |
| `/clean` | remove the session's worktree once it is [merged](#clean-up-merged-worktrees), and stop what runs there, asked first; on a project, the next of its merged ones |
| `/agents` `/shells` `/hidden` | show agents, shells, hidden |
| `/group [project\|state\|topic]` | the next view, as `ctrl+s`; with a view, that one |
| `/default <harness\|shell>` | what a line naming no harness starts (`list.default` in `config.json`) |
| `/config <request>` | mail the agent session under the cursor to change Relay's config for you (`/config put plans in their own tab`); it is pointed at `config.md` beside your `config.json`; restart `rl` after |
| `/setup` | the setup walk |
| `/report [what went wrong \| dismiss]` | report a bug (its words the title: one enter posts it) or a harness change (below), or dismiss the changes |
| `/update` | install the latest release now ([Update](#update)) |
| `/whatsnew` | what the latest release brought, in the reader |
| `/restart` | run `rl` anew in place, the new build where one came (`rl was rebuilt · /restart`), keeping the row, view and search; not while a stop or start is under way |
| `/help` | the keys |
| `/quit` | quit |

A rename reaches the harness where it can: a Codex thread is renamed on its daemon at once; a
Claude background session takes it the next time Relay starts it (carrying it on, or waking it for
mail). Otherwise (a hooked session, a held one) the name is Relay's, shown with the harness's own
dim beside it; search finds both. An empty name goes back to
the harness's own.

### To-dos

`/todo merge it` puts something on your to-do list, with the session (or project) under the cursor
as where it came from. Start with a time to be reminded: `in 2h`, `5pm`, `tomorrow 9am`,
`fri 14:30`, `next week`, `2026-12-28 09:00`. A day alone is 9:00 that day; a time alone, the next
time it is that. `/todo tomorrow` with nothing after it is `come back to this`.

![The to-do list, each item with its session or project and when it is due](docs/img/todo.svg)

`/todo` alone opens the list: what is due, what has no time, what is to come, then what you did in
the last week.

| key | does |
| --- | --- |
| type, `enter` | add one, from where the cursor was when you opened it |
| `space`, or a click on its box | tick it off, or back |
| `enter` | go to the session it came from; where that is gone, to its project |
| `ctrl+r` | edit it, its time at the start (take that away and it has none) |
| `ctrl+x ctrl+x` | delete it |
| `esc` | back |

One that is due shows in amber on its session's row, which then counts as needing you (`ctrl+n`
goes to it), and in the footer and the header. A session you hid is back on the list until you tick
the to-do off, so `/todo mon 9am` and `/hide` park a session until Monday.

Relay has no daemon, so nothing reaches you while the list is closed: what came due meanwhile shows
when you open it. Agents can add, list, edit, tick off and delete them for you too: "remind me
tomorrow to merge this", "what is on my to-do list?". They are kept in `~/.relay/todo.json`.

### Codex

Relay never holds a Codex session; every thread runs in Codex's app-server daemon (started if none
runs). `codex <prompt>` starts a thread and its first turn there, with your own `config.toml`; bare
`codex` runs Codex's TUI here. `enter` on a Codex row is `codex resume <id>`, and quitting it is the
detach. A turn waiting on an approval shows `needs input`; `codex resume` shows the prompt. The
threads Relay started stay listed as `resting` once the daemon unloads them (the latest 50); an
empty thread (no name, no prompt yet) isn't listed.

## Messaging

After setup, every agent has three messaging tools from Relay's MCP server: `who`, `send` and `inbox`. Ask in
plain words:

> ask the codex session in moonbase to review my diff and send me what it finds

> when the tests pass, tell the claude session "pixel-pets" to rebase on main

Codex is pinged when mail arrives; an idle Claude is woken to read it at once by Relay's waiter
hook, a busy one hears of it through its hooks at the end of its turn; Antigravity hears
of it at its next turn, and an idle one Relay holds is nudged (the mail's line typed into it,
when nobody is attached and nothing was typed lately); the others read it when they call `inbox`.
`send` says which. The [messaging guide](docs/messaging.md) has how it works and more
use cases.

For work that takes many sessions, one of them can run it: `rl topic coordinate <topic> <session>` makes
a session the topic's coordinator, which starts the others, hears when each finishes or needs you, and
closes them, 6 open at a time. See
[A coordinator and its workers](docs/messaging.md#a-coordinator-and-its-workers).

Agents can also use `send_same_project`, which reaches only sessions in their own project. Allow that
one tool and they message each other there without asking you, while `send` still asks: see
[Allow messages within a project](docs/messaging.md#allow-messages-within-a-project).

## From the shell

```sh
rl new [--harness H] [--cwd DIR] [--name NAME] [--topic T] [--bg] [--name-only] [-- ARGV...]  # start one (no arguments: a shell); prints its name or id
rl ls [--json]                       # the list once
rl attach <name>                     # ctrl+\ detaches
rl stop <name>                       # close a running session
rl rm <name>                         # remove one that is not running
rl color <session> <name|#rrggbb|none>   # a held name, or a row key (n:claude:<id>, o:claude:<id>)
rl topic coordinate <topic> <session>   # the session runs the topic: starts the others and hears of them
rl topic status|pause|resume|end <topic> # how it stands; start and tell nothing for now; no coordinator any more
rl topic limit <topic> <n>           # how many workers may be open at once (6)
rl setup [--yes | --check | --remove] [--harness H]
rl report [WORDS] [--no-doctor] [--dry-run | --dismiss]   # report a bug or a harness change, only on your yes
rl update [--check]                  # install the latest release now (or only say if one is out)
rl doctor                            # harnesses found, their versions, annotate on or off, every drift noticed
rl edit FILE...                      # what ctrl+g runs: a harness's prompt opens its last reply; anything else your editor
rl mcp --harness H                   # the MCP server agents run
```

`rl new --topic billing` files what it starts, as `topic:billing` does on the list's command line, and
`--name` names it: in its harness where that takes a name at its start (Claude with `--bg`, Codex), else in
Relay. `rl new --harness claude -- <prompt>` runs a Claude that Relay holds; with `--bg` it starts in
Claude's own background instead, as from the list. Codex always starts in its own; `--bg` on a harness
with none is an error. With `--bg` the words after `--` are its first prompt, never flags. So an agent
can start others:

```sh
rl new --harness claude --bg --name invoice-api --topic billing --cwd ../api -- "build the invoice endpoint"
```

`rl ls --json` gives each row `kind` (`held`, `background`, `terminal`), `id`, `name`, `harness`,
`state`, `status` (`live`, `ended`, `lost`), `folder`, `started` and `holder_pid`; a harness slower
than 5s is left out and named on stderr. `rl hook` is what an agent's hooks call.

A session Relay holds gets `RL_SESSION` (its name), `RL_SESSION_AGENT` (its harness, `sh` for a
shell) and `RELAY_HOME`. For a zsh prompt: `PROMPT='${RL_SESSION:+[$RL_SESSION] }'$PROMPT`.

## Harness profiles

A harness is a YAML profile: `antigravity`, `claude`, `codex`, `cursor`, `opencode` and `sh`
are built in, and files in `~/.relay/detect/` merge over them or add new ones (unknown keys are
an error). The keys are in [ARCHITECTURE.md](docs/ARCHITECTURE.md#harnesses); see
`detect/claude.yaml` and `detect/codex.yaml`.

## When a harness changes

Relay depends on details of Claude and Codex that an update can change (`claude agents --json`, the
id `claude --bg` prints, Codex's app-server methods, the subcommands Relay runs). When one stops
being what Relay expects, Relay turns off only what needs it and the footer says so: `codex 0.170.0:
thread/name/set gone, rename stays in Relay · /report`. `/report` (or `rl report`) shows the GitHub
issue it would post and posts it only on your yes (through `gh`, else a prefilled link). No
conversation content is kept.

## Reporting a bug

`rl report the list froze after /restart` (or `/report the list froze after /restart` in the list) opens one screen for a bug
and each harness change not yet reported: `tab` between them. The bug's title is what you said,
and the screen opens on `Post`: `enter` posts it. Its description is a template with what you said
under "What happened" (following the title until you edit it), opened in your editor on `enter`, and what `rl doctor` says goes with it
unless you untick it (your home folder written `~`). The issue is shown word for word as it will
be posted, and posted only when you choose `Post`. Without a terminal, or with `--dry-run`, it is
plain prompts instead.

## Known limits

- Relay never reads a harness's screen to act: it uses only what a harness documents (its CLI,
  `claude agents --json`, Codex's app-server, the hooks). So a Claude is renamed only when Relay
  next starts it, and waking an idle Claude background session for mail that has no waiter (one
  started before `rl setup` added it) carries its conversation on in a new background session under
  a new id (your name, pin and colour move to it; the old row is hidden, not removed). It types into
  a session in one case only: a mail nudge into an idle Antigravity session it holds
  ([messaging guide](docs/messaging.md)).
- `rl mcp` in Codex can't tell which thread called it: a Codex caller passes `from`/`as` itself.
- Antigravity's state comes from its hooks once `rl setup` adds them (`~/.gemini/config/hooks.json`);
  without them, and it has no screen patterns of its own, it is a guess.
- A Codex thread started with bare `codex` is listed only while the daemon has it loaded.
- Not run live yet: Codex's `turn/interrupt` and `thread/delete`, and starting the Codex
  daemon.

## Docs

[messaging.md](docs/messaging.md), [ARCHITECTURE.md](docs/ARCHITECTURE.md) (how it is built),
[PRODUCT-ROADMAP.md](docs/PRODUCT-ROADMAP.md). The screenshots are made by `scripts/screenshots`
(needs tmux and python3), the recording by `scripts/demo-video` (also rsvg-convert and ffmpeg), both
on a made-up machine `scripts/demo-stage` sets up.

## License

[MIT](LICENSE), © 2026 instilled.
