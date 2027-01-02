# Relay — architecture

The [README](../README.md) says what Relay is for; this file says how `code/` is wired and names the
code to read. The keys are one table in `rl/src/tui/help.rs`, the `/` commands one in
`rl/src/tui/slash.rs` (each with the words the menu `/` shows, `tui/menu.rs`: while a command is
still being named, the ones it may be — by prefix or alias, then inside a name, then by a word of
what it does — the one `tab` takes lit, `↑↓`/`^k^j` moving the light and `enter` running it, at most
`menu::MOST` rows, placed so it never covers the row under the cursor).

## Processes

No daemon, no database: two kinds of process and one file tree.

```
rl (list, commands) ──Unix socket──▶ rl-session (one per held session: PTY, ring, screen, socket)
   │  └──lists, starts, stops──▶ claude agents / claude --bg · codex app-server
   ▼
~/.relay ◀── rl hook (an agent's hooks) · rl mcp (an agent's MCP server)
```

- `rl` is started by you: the list, or a command.
- `rl-session` is started by `rl new` (found next to `rl`), forks away, owns one terminal, outlives
  `rl`, and writes its session's state from the screen to `state.json`.
- `rl hook` and `rl mcp` are `rl` run by an agent. A hook writes a file and exits 0, quickly; the
  one exception is Claude's mail waiter (`rl hook claude Wait`, `hook/wait.rs`), an `asyncRewake`
  hook that runs in Claude's background while the session is idle and exits 2 when mail comes.

Folders are the truth: liveness is read from files and sockets; every write is `rl_core::atomic`.

**A new build** (`rebuilt.rs`). A process records its executable's path once, at start
(`rl_core::own_exe`: on Linux a later `current_exe` reads `<path> (deleted)`), and its identity
(device, inode, mtime, length). Another identity at that path is a new build: a `cargo build`, or a
release update (`install-release`: copy beside, `rm`, `mv`, so a moment with no file, which counts
as "not yet"). It is taken once settled (mtime 2s old), with the `rl-session` beside it new and
settled too (or, where a build left it alone, once `rl` has been settled 10s), and once
`<path> --version` exits 0 within 2s; then the process `exec`s it in place with its own arguments,
keeping the pid, stdin and stdout. An `exec` that returns puts SIGPIPE back to ignored and the
signal mask back (std resets both before it tries). The dev shim (`scripts/relay-dev`) and
`scripts/install` touch a stamp (`target/<profile>/.rl.built`), never `rl`, so a no-op build is no
new build. What it carries goes in one variable, taken out of the environment first thing in
`main` so no child inherits it, and read strictly: no unknown field, none missing (`null` where
empty), no fallbacks:
- `rl mcp` looks between requests only: it reads stdin through its own buffer, and looks when that
  buffer is empty and `poll` says nothing came for 1s. Mail an `inbox` claimed is delivered or put
  back before the next read, so nothing is held over the swap. `RL_MCP_RESUME` carries what
  `initialize` negotiated and the caller, and the new build answers the next request as the old
  one would. A build that fails the check or the `exec` is logged once and not tried again (one
  that only timed out, up to 3 times); one whose blob doesn't read says so on stderr and exits.
- The list looks on its 3s tick and says `rl was rebuilt · /restart`. `/restart` (also with no
  new build; not while a stop or start is under way) gives the terminal back as a quit does and
  `exec`s; `RL_RESUME` carries the row under the cursor, grouping, toggles and search
  (`tui/restart.rs`). One that doesn't read is
  passed over with a footer line. Holders are not restarted: they keep their `rl-session`; the new
  list attaches to them and starts new ones from the `rl-session` beside it.

**An update** (`update.rs`, `tui/update.rs`) is how a new build arrives for a release install. While
the list runs, a task looks every hour whether a day has passed since the last check (none for a
`dev` build, none with `setup.update: off`). If so, it asks GitHub's API for the latest release
with `curl`, writes its notes to `update/whats-new.md` and keeps what it found in
`update/state.json`. A tag of a day not before ours, and not ours, is newer. With `auto` (or
`/update`, `rl update`), the release's own `install.sh` runs with `--version <tag> --bin-dir
<this rl's folder>`: its copy-beside-then-rename is the new build `rebuilt` notices. The footer
reads the state file (by its mtime, as drift's) and says `updated to relay … · /whatsnew` or
`relay … is out · /update`.

| crate | holds |
| --- | --- |
| `rl-core` | home paths (`Home`), atomic writes, state words, time |
| `rl-session` | the holder binary: PTY, ring and screen, socket protocol, state from the screen |
| `rl-detect` | profiles, the `Harness` trait and its implementations, setup's parts, drift notices |
| `rl` | the `rl` binary: commands, the list (`tui/`), rows, hooks, MCP, mail |

## Files

`~/.relay` (`RELAY_HOME` moves it; `Home` names every path).

| path | holds |
| --- | --- |
| `sessions/<name>/` | a held session: `meta.json`, `state.json` (from the screen), `hook.json` (from its hooks), `exit`, `sock` |
| `state/<agent>/<id>.json` | a session Relay doesn't hold, as its hooks tell it |
| `mail/<key>/` | waiting messages; `delivered/` kept 7 days; `.told` (the newest mail the session was told of), `.waiter` (the pid of its armed mail waiter) |
| `attached/<harness>-<id>`, `….typed` | that you are attached to a session now (the list's pid), and when you last typed into a held one through Relay's attach |
| `sessions/<name>/nudged` | when Relay last typed a mail nudge into a held session |
| `notes/<project>-<hash>/<path>.json` | your notes on a file in the reader, by its path inside its checkout (every worktree of a repo shares them; outside git, `notes/<sha256 of path>.json`): draft, sent or resolved, each with the text it is on |
| `wrote/<agent>/<id>.json`, `sessions/<name>/wrote.json` | the markdown a session wrote (its hooks) or asked you to read (`show`), newest first |
| `replies/<agent>/<sha256 of session id>.md` | the session's last reply, written by its end-of-turn hook for `rl edit` only while `setup.annotate` is on (agy: `….path`, where its transcript is, the one place Relay reads a harness's own file). By the session, not its process: a harness may end an idle session's process and carry it on in another (Claude's background does after an hour). Removed 30 days after it was written (`replies::sweep`, at each turn's end). 0700/0600; `rl setup --remove` deletes `replies/` |
| `replies/read/<agent>-<sha256[..12]>.md` | the copy of a reply the reader opens, by its session and text (its notes kept by this path); removed, with its notes, when both were last touched over 7 days ago (`replies::sweep_read`, at each turn's end and each `rl edit`) |
| `read.json` | each file you have read in the reader, as it stood (its last change) then |
| `todo.json` | your to-dos (`store/todo.rs`): what, when it is due, the project and the session it was formed from, and which harness's agent added it; done ones go after 7 days. A file that does not read is said, never written over |
| `topics/<slug>/` | a topic with a coordinator (`store/topic.rs`), and only such a one: `topic.json` (the coordinator, the workers by mail key with their marks, the queue, the starts under way, the limit), `brief.md` (yours), `memory.md` (the coordinator's), `log.jsonl`, `events/` (what hooks told, not dealt with yet), `settling` and `again` (see "Coordinated topics"). `<slug>.lock` beside it. 0700. What the list groups by stays `topic_of` in `config.json`; `topic::file` changes both |
| `config.json` | harnesses, badges, declined setup, list prefs (grouping, toggles, order, hidden, pins, names, colours), `keys` (`detach`, `read`, `back`), `reader.ignore` (regexes over a path from its checkout's root that a session's markdown is never to read by; default `^\.[^/]+/` and `(^|/)CHANGELOG\.md$`; yours replace them), `reader.groups` (an ordered list of `{"name", "match": [regex], "quiet"}` over the same path: a file is the first group's whose regex matches, after `ignore`, else the implicit `rest`'s; names unique, not empty, not `all`; a `rest` entry takes `quiet` only, a `match` on it is an error; a bad regex is skipped and said as `ignore`'s are; none, or `rest` alone: one list, no tabs, no group named). Strict: an unknown field (`reader.plans`, or one in a group, too) is an error; `$schema` alone is allowed, kept, never added |
| `config.schema.json` | the JSON Schema of `config.json` (`schema::json`, `additionalProperties: false`), written by `rl setup` and by the list's start where missing or stale |
| `config.md` | the guide an agent reads to change `config.json` (`config_guide::text`: rules, recipes, the key reference from `schema::TOP`); `/config` points it here. Written with the schema, at the same moments (byte compare) |
| `detect/*.yaml`, `plugins/` | your profile overrides; your own badge scripts |
| `drift/` | what Relay noticed a harness change in |
| `trace.log` | phase timings, only under `RL_TRACE=1` |

## The list

- **Sources.** Held sessions from `sessions/`, hooked ones from `state/`, Claude's and Codex's own
  by asking them (`Harness::sessions`), each on its own task and interval (`tui::live`): a slow one
  holds up no other, a failing one keeps its last rows marked stale. The first frame waits for none
  of them. What the file watch, the 3s tick and a lister's answer make the list read again is read
  off the UI thread (`tui::Reads`), one read at a time; a read begun before a newer one is dropped.
- **Rows.** `rows/` merges and dedupes them (a native row hides the hooked row of the same session)
  and groups them under a project: a folder you named, else its git checkout (`git::project`;
  worktrees under their main one). State comes from the hooks, then the harness's listing, then
  regexes over a held session's screen.
- **Pull requests** (`prs.rs`). On the 3s tick, each project's branches that are checked out where
  something is on the list and due go to GitHub in one `gh api graphql` call, off the UI thread, and
  the list draws what was last said (`asked.rs`, the badge commands' too). A branch is due after 5
  minutes, 30s while its build runs or within 3 minutes of a push, and at once when git has written
  its `origin` ref since. An answer names the branch's base and what goes to it, so a stack
  (`prs/stack.rs`) is followed a step a tick, its branches asked about like the rest, down to the
  default branch; the peek draws it (`tui/stack.rs`). A failed call keeps the last answer, for 10 minutes at most.
- **Merged worktrees** (`clean.rs`, `tui/clean.rs`). The same call asks for the pull requests merged from
  each branch worked on in a project's worktrees (their own `logs/HEAD` names them), with their commits. A
  worktree with any is looked at every 60 s, off the UI thread (`clean::check`: `git status`, then each
  branch's tip against those commits, else the default branch). `/clean` looks again, finds what listens
  from there with `lsof` (by port, then by folder), and asks, as `r` after `ctrl+x` twice does there; on
  `y` or `r` it stops the sessions through their harness, sends the services SIGTERM, looks once more, and
  runs `git worktree remove` without force. Only then are the sessions hidden (`y`) or deleted by their
  harness (`r`). A lock Claude left (`claude session … (pid N …)`) is let go of only once that process has
  ended.
- **Command line** (`tui/cmdline.rs`). A first word a profile claims starts that agent with the rest
  as its prompt; `!` runs the line in a held shell; `/` is a command.
  `rl new --bg` starts an agent the same way from a shell (`cmd::new`), and files it under `--topic` by
  the key the list will know it by; without `--bg`, a Claude is held.
- **Attach.** A held session: its socket, the screen, then live bytes; `ctrl+\` detaches: the byte
  `0x1c`, or the escape a terminal sends once the program has switched on an enhanced keyboard
  (kitty `ESC[92;5u`, xterm `ESC[27;5;92~`; `keys::find`, any ctrl key in all three; `keys.detach`
  and `keys.read` in `config.json` must be ctrl keys, `keys.back` is any). A native
  one: its harness's attach argv in this terminal (`attach::native`). Which a row gets is
  `Harness::attach`. Going, the screen is handed over inside a synchronized update
  (`tui::hand_screen`), so the shell's screen from before `rl` never shows in between; it ends when
  a held session's screen is replayed, or when a native command ends a frame of its own (Claude
  wraps each), else once its output settles (40 ms quiet, 500 ms at most; `attach::Synced`).
  Coming back, the list takes the screen in one synchronized update and draws its
  first frame while the terminal settles (60 ms); what the terminal sent in the handover is dropped
  after, before any input is read.
- **Timing.** `RL_TRACE=1` writes each phase's milliseconds to `$RELAY_HOME/trace.log` (`trace`):
  the start, key → frame, reads, attach and return. Off, it costs nothing.
- **Actions.** Stop, remove and rename are whatever `Harness::actions` offers; a refusal's stderr
  stands in the footer and the row stays. A name a harness can't take stays Relay's.
- **Peek** (`tui/peek.rs`). `space` opens a pane under the list on the session under the cursor:
  its name, harness and state, then its last lines as `Harness::peek` gives them. Asked on a
  blocking thread once the cursor has rested on a row (150 ms), again every 1.5 s while it stays;
  an answer for a row the cursor has left is dropped, so a slow harness never holds up a key.
  Read only: nothing is sent to the session. `space` or `esc` shuts it.
- **Annotate** (`annotate.rs`, `rl edit <args>`). `ctrl+g` in Claude, Codex or agy runs the harness's
  editor, set to `rl edit`: Claude's `env.VISUAL` (user settings and Relay's held `--settings`), the
  others' variable in the terminals Relay starts or attaches (`annotate_env`). A file that matches a
  profile's `annotate.prompt`, given alone, and whose session has a recorded reply opens that reply in the reader alone (`tui::edit`); `s`
  writes `> quote` and the notes into the file, `q` leaves it. On the list, `ctrl+g` on a row opens
  the same reply (`App::open_last_reply`): its reply is found by its session and its
  profile's `annotate`, whether a process of it runs or not. `rl edit` knows its session by the agent
  process it runs under (`session_of`: the hooks' word with that pid, else `RL_SESSION`'s; for Codex
  `RL_EDIT_SESSION`). The header is `rl edit`'s, `t`/`w` are refused, and `s` mails the
  notes to the row's session (`notes::reply_mail_text`), nothing typed into its prompt. Anything else (`+12 file`, two files,
  `-x`) goes to your own editor with every argument, its exit status `rl edit`'s: `$RL_EDITOR`, the
  `VISUAL` setup replaced (`setup.editor_was`), the shell editor setup found where there was none
  (`setup.editor_found`: Claude's settings hide your shell's `VISUAL`), `$VISUAL`, `$EDITOR`, `vi`,
  Relay's own passed over. The wizard names the same choice (`own_editor_after`). `rl doctor` says
  `annotate: on`/`off` and, on, each annotate harness whose hooks or editor `rl setup --check` names.
- **To-dos** (`tui/todo.rs`, `store/todo.rs`, `when.rs`). `/todo <when> <what>` keeps one with what is
  under the cursor; `/todo` alone opens the box that lists them. An item names its session by its
  mail key, which it keeps where it is carried on (`mail::now`), and by its row's key; removing the
  session leaves it the name only. Each read of the rows reads the to-dos too and puts a session's
  open ones on its row (`Row::todo`), so one that comes due shows at the next 3s tick: its row wants
  you (`rows::todo_due`) and is on the list even where it is hidden. Nothing runs while the list is
  closed. `when::take` reads a time at the start of the text, only where the words are one whole.
- **Reader** (`tui/reader/`). `/open <file>` (or `ctrl+]` / `/open` alone, a picker of markdown files from
  `git ls-files`: on a session, its own checkout's first (its worktree where it has one; what it
  wrote unread, then changed, new and `▤ on branch` before the rest, newest first: on branch is
  what the branch added or changed since the default branch, `docs/branch.rs`, diffed once per
  HEAD, listed only and never to read), then what changed or is on the branch only in the
  project's other worktrees, with their branch; on no session, every checkout's together, newest first; one row per path inside the
  checkout, its copies with other text under `→`; found off the UI thread in two goes, its own
  checkout's shown as soon as they are in and the other worktrees' merged in after (the cursor
  stays on its file once moved, the filter stays), those the sweep asked lately taken from it
  without asking git (`Sweeps::seen`) and the rest asked 8 at a time; reopened over the same
  folder, the list last found shows at once and the fresh one takes its place; with `reader.groups`, its
  title has a tab per group with files, `all 9 │ plans 3 │ docs 4 │ rest 2` (counts of what the
  filter leaves, which searches the tab shown), `tab`/`shift+tab` or a click switch them, the last
  one chosen kept for the next picker while the list runs, and on a narrow box the tabs lose their
  counts, then all but the one shown, before the title does) draws a markdown file (`md`: pulldown-cmark with source
  offsets, syntect for code) over the whole screen, under a header that keeps its context in sight:
  project, branch and path inside the checkout (and the branches holding other text of it, `w`
  to switch), what `git status` says of it (asked off the UI thread with the file's check)
  and its age, the row it was opened from, who notes go to, and the headings the top line is
  under. A note is on blocks or a phrase
  and keeps their text and some around it (`md::anchor`), so it is found again when the file
  changes (looked at every second), else shown as orphaned; notes live in `notes/`, never in the
  file. `s` sends the drafts as one mail from `you` to the row it was opened from, or the one `t`
  picks, through the same `mcp::deliver` as `send`; an agent answers with `resolve`. Where a
  session wrote the file, the header says `by` it, then `to read`, its group where there are
  groups, and how it stood when opened (`to read · plans · read me`, `updated`, `✓ sent`).
- **What a session wrote** (`docs.rs`, `store/wrote.rs`). Claude's `PostToolUse` (Write, Edit,
  MultiEdit; the profile's `wrote`) has `rl hook` keep each markdown file it wrote. Where a session
  works in a worktree of its own, `git --no-optional-locks status` there (`docs/sweep.rs`: off the
  UI thread, one sweep at a time, one call per worktree, every 10s where a session is active, else
  60s, and at once when the reader closes on a file there) adds the markdown changed or new in it
  to every agent row in it (whatever its harness; one a hook told of stays the session's that
  told). The main checkout is shared, so there it is hooks only. Only a file inside the session's
  project (its main checkout or any worktree of it) counts; scratch elsewhere (a temp folder,
  `~/.claude`, another repository) is neither to read nor listed, unless `show` named it. Every such file is one to read,
  unless its path from its checkout's root matches `reader.ignore` (defaults `^\.[^/]+/`, any
  hidden top folder, and `(^|/)CHANGELOG\.md$`; yours replace them; a bad regex is skipped and
  said in the footer and by `rl doctor`); MCP `show(path, note?)` makes one to read whatever its
  path. Each falls in a group of `reader.groups` (the first that matches, else `rest`), named
  before it in the tag (`▤ plans · plan.md · read me`); a `quiet` group's files never want you
  (not sorted, counted, `◌ hidden`, nor `ctrl+]`'s; still listed, `▤ read me` dim in the picker),
  and name the tag, dimly, only where no other file has something to say. Each stands as `read me` (never opened, or changed since you read it as it stood:
  `read.json`), `N notes unsent`, `✓ sent`, `updated` (changed after the notes went), or quiet.
  The row's tag names the one with something to say, unread first: `▤ plan.md · read me` (rose;
  `· updated` too), `· 2 notes unsent` (amber), `· ✓ sent` (dim); several unread, `▤ 3 to read`;
  nothing to say, the newest dimly by name; where a name does not fit, `▤ 1 to read`. Unread wants
  you as a waiting session does (sort, the title's count, `◌ hidden N`, the header's `· N to read`
  for those under hidden rows). `ctrl+]` (`keys.read`) is the one key for what a session wrote, on
  its row and attached alike: the picker (`open_picker_for`, one path for both), over the folder it
  reads in (`App::reading_folder_of`: its own checkout where it is a worktree of its project, else
  its project, else where `rl` started), what it wrote first, unread first (`▤ read me`, else
  `▤ wrote`), its default plan at the top under the cursor (`pick::default_plan`: the newest that
  wants you, else the newest it wrote), so one `enter` reads it; a remembered group tab that would
  hide it gives way to the plan's own (`Picker::settle_tab`). Off a session's row, the picker over
  the project the cursor is on. A click on the tag reads what it names (several: the picker);
  `space` shows an unread one's first lines.
- **Read while attached.** `keys.read` is watched in both attach loops and never reaches the
  session. A held one is let go of (`Ended::Read`; the holder keeps its screen) and attached
  again after; a native one is paused (`attach::native::Paused`): its pty kept, its output
  drained and dropped. The list shows the picker as its row's `ctrl+]` does (the same folder, first files and cursor), then the reader (full screen,
  as from the list), notes going to it; `back` steps out, from the picker to the session. Taken again, what the program asked of
  the terminal (alt screen, modes, kitty keyboard; `AltScreen::again`) is asked again, and it is
  made a row shorter and given its size back 200 ms later: a size the same as before sends no
  SIGWINCH, and a bare SIGWINCH does not make every program draw in full.

## Harnesses

A harness is `detect/<name>.yaml` plus the code that binds it. The built-in profiles are compiled in
(`rl-detect/src/registry.rs`) and `~/.relay/detect/*.yaml` merges over them field by field; unknown
keys are an error. A profile is data (commands, arguments, words); what Relay does with them is
code, on stable contracts only: a CLI's documented words, `claude agents --json`, Codex's app-server
schema, the hooks a harness calls. Relay never reads a screen to act, so a new harness version can
turn a feature off (noticed as drift) but never misfire. It types into a session in one case only:
a mail nudge into an idle session it holds whose harness has no documented way in (`sessions.nudge`,
`held::nudge`), behind guards, the screen never read back.

| profile key | holds |
| --- | --- |
| `kind`, `bins`, `words` | agent, shell or command; binaries to match; first words that start it |
| `prompt`, `resume` | where a first prompt goes; arguments that carry a conversation on |
| `hooks`, `sessions.hooks` | the hook dialect, the events and the settings file Relay writes them to; its `shape` (`grouped`, Claude's; `named`, Antigravity's `{"relay": {...}}`), the payload's `fields` where they are not Claude's names, how its hooks tell of `mail` (`claude`, `antigravity`), and a `wait`er (Claude's `asyncRewake`) |
| `patterns`, `timing` | regexes over a held session's screen (its state only) |
| `sessions.list` | the listing and its `reader` (`claude-agents`, `codex-threads`) |
| `sessions.attach` `start` `stop` `remove` `ping` `logs` `rename` | argv or RPC for each, with `{id}`, `{name}`, `{text}` |
| `sessions.nudge` | what submits a typed line (`"\r"`): an idle held session with no `ping` is nudged with the mail's line |
| `mcp`, `settings` | where the `relay` MCP server is registered and `mcp.cli`, the harness's own words that add and remove it (`agy mcp`; needed unless a `sessions.list` reader's harness registers it its own way, as Claude's and Codex's do); global keys setup sets |

A profile alone adds a harness that uses integration Relay already has (held sessions, a hook
dialect, an MCP style, a listing a reader parses). A session protocol of its own, like Codex's,
needs code.

**The trait** (`rl-detect/src/harness.rs`) is a set of intents; each harness binds its own steps,
and callers ask an intent and show what came of it, never a harness's name:

```rust
pub trait Harness: Send + Sync {
    fn info(&self) -> &Info;
    fn sessions(&self, wait: Duration) -> Listed;
    fn start(&self, s: &Start) -> Result<Started>;     // Background(id) | Here(argv) | Held(args)
    fn attach(&self, s: &Session) -> Attach;           // Held | Argv | CarryOn | No
    fn actions(&self, s: &Session) -> Actions;         // stop, remove, rename
    fn stop(&self, s: &Session) -> Result<()>;
    fn remove(&self, s: &Session) -> Result<()>;
    fn rename(&self, s: &Session, name: &str) -> Renamed;
    fn notify(&self, s: &Session, mail: &Mail) -> Notified; // Woken | Queued | Now | Nudged | NextTurn(why) | ByHooks | AtNextInbox | Failed
    fn peek(&self, s: &Session, rows: usize) -> Peek;  // Lines(text, newest last) | Nothing(why)
    fn setup(&self, env: &dyn Fn(&str) -> Option<OsString>) -> Result<Vec<setup::Part>>;
    fn caller(&self, env: &dyn Fn(&str) -> Option<String>) -> Option<String>;
    fn check(&self) -> Compat;
}
```

| | Claude (`claude_native`) | Codex (`codex_native`) | held (`harness::Held`: Antigravity, shells, …) |
| --- | --- | --- | --- |
| list | `claude agents --json --all` | app-server `thread/list`, `thread/read` | `sessions/` |
| start | `claude --bg [-n name] [prompt]` | `thread/start`, `turn/start`, then lets go | `rl-session` with the profile's argv |
| attach | `claude attach <id>` | `codex resume <id>` | Relay's own |
| stop / remove | `claude stop` / `claude rm` | `turn/interrupt` / `thread/delete` | close the holder / remove its folder |
| rename | at its next start (`-n`) | `thread/name/set` | Relay's only |
| mail | its waiter armed (`Reach::waiter`): now; else woken: `claude stop`, then `--resume <session> --bg "<line>"`; busy: its hooks | `codex queue` | its ping; else held and idle by its hooks: nudged (`sessions.nudge`, `Holder::type_in`); else its hooks at the next turn, or the next `inbox` |
| peek | `claude logs <id>`, read back on a 300×100 screen | `thread/read` with its turns, in words (`›` prompt, `$` command, `~` file); never starts the daemon | the holder's screen (attach for the screen, read to `ReplayEnd`, hang up: no input, no resize) |

One open in another terminal is peeked at only where it is a thread on Codex's daemon; elsewhere the
pane says it runs there: Relay reads no other terminal's screen.

What `notify` needs of Relay's own stores comes in the session (`Session::attached`, `Session::reach`:
an armed waiter, whether its hooks last said idle, when you last typed into it), filled by
`mcp::deliver`; the harness alone decides what to do with it. Held sessions are stopped, removed,
peeked at and typed into through `Holder` (`rl`'s `cmd::Store`): `type_in` attaches to the holder's
socket with nothing replayed, sends the text, then the submit 150 ms later, and lets go (never
`Close`).

Codex is never held: JSON-RPC over a WebSocket to `codex app-server proxy`, starting the daemon if
none runs. Waking a Claude starts a new session on the same conversation; Relay carries the row
over (name, pin, colour, place, mail) and hides the old one (`ListPrefs::carry`).

## Mail and MCP

`rl mcp` is hand-written JSON-RPC 2.0 on stdio with these tools: `who`, `send(to, text)`,
`send_same_project(to, text)`, `inbox`,
for your to-do list `todo_add(text, when?)` (from the caller's session and project), `todo_list`,
`todo_edit(id, text?, when?)`, `todo_done(id, done?)` and `todo_delete(id)` (a tool each, as a
harness allows one by its name),
and for the reader `notes(path)` (a file's sent, unresolved ones), `show(path, note?)` (a file to
read, on the caller's row) and `resolve(id, reply?)`;
and for a topic with a coordinator `topic_start`, `topic_status`, `topic_read`, `topic_mark`,
`topic_stop`, `topic_memory` and `send_same_topic` (see "Coordinated topics").
The caller is `RL_SESSION` under a held session, else the harness's answer (`Harness::caller`), else
the `from` / `as` it passes. `send` writes a file under `mail/<key>/`, then asks the recipient's
harness to `notify` and says what came of it (`mcp::deliver`, which the reader's `s` uses too). `inbox` claims files by rename and moves them to
`delivered/` once the reply is written: delivery is at least once. A busy agent hears of mail
through its hooks, the only output `rl hook` writes, in its profile's way (`sessions.hooks.mail`):
Claude's `UserPromptSubmit` context and `Stop` block, Antigravity's `PreInvocation` injected step
and `Stop` continue; a turn's end tells once per mail (`.told`). An idle Claude is woken by its waiter (`rl hook claude Wait`: armed
from `Stop`/`SessionStart`, disarmed by any event that says it works, waits on you or ended).
`docs/messaging.md` has the table per harness.
`send_same_project` is `send` held to the caller's project (`rows::project_of`). It is a tool of its
own because harnesses allow an MCP tool by name, not by argument, and since you may allow it unasked,
the caller is never taken on its word (`Server::proven`): its environment, else the id its harness puts
on the call (`Harness::call_from`: Codex's `_meta.threadId`), else `from` only where the server runs in
that session's project. `rl setup` keeps the approvals you set on Codex's entry. A new `rl` build is taken between requests without
a new `initialize` (see "A new build" under Processes).

## Coordinated topics

One session of a topic can coordinate it (`rl topic coordinate`, `coordinate.rs`); the others are its
workers. There is no daemon: what has to happen is done by `rl topic settle <slug>` (`settle.rs`), which
a hook starts.

- **A hook tells.** After writing its state, a hook whose session is in such a topic (`mcp::own_keys`,
  `topic::of`) leaves an event, `turn-ended`, `needs` or `ended`, and starts `settle` in a session of its
  own with no stdio (`topic::settle_soon`), so it outlives the hook, its timeout and its terminal, and
  holds no pipe the harness waits on. An end of turn kept going by mail (`news`) is none. With no
  `topics/` all this is one look.
- **`settle` acts.** One at a time (`settling`, an `flock`); others leave `again` and go. It waits 5 s for
  more, files the sessions the list has in the topic and its files do not (`topic::reconcile`), mails the
  coordinator one report from `relay`, and only then deletes the events: killed midway it may tell
  something twice, never lose it. What the coordinator does is reported to nobody, so no report causes
  one. Then it starts what is queued. Paused, or with the coordinator gone, events stay.
- **A place before a start.** `worker::take` adds to `starting` under the topic's lock, so starts at once
  never pass the limit; it becomes the worker once the session is there, and is given back where the
  start fails or its process is gone (`topic::interrupted`).
- **Carried on.** Every read of `topic.json` resolves its keys by `mail::now`, so a Claude woken as a new
  session keeps its role and mark. While it is being woken (`.telling` in its mail folder) what its hooks
  say of its end waits.
- **Roles** (`mcp/topic_tools.rs`). The coordinator's tools need the caller proven: its environment or
  the id on its call, never `from`. A harness whose own sessions neither tells (`Harness::tells_caller`)
  cannot coordinate unless Relay holds the session.
- **Locks.** Where both are needed, `config.json`'s is taken before a topic's, and neither is held while
  a harness is asked.

## Setup and drift

`rl setup` applies each harness's parts (`setup::Part`: hooks, MCP entry, settings key, the annotate editor, opt-in as `setup.annotate`), each
answering "would a run change this?" from the files alone, so `--check` runs no harness. Files are
edited in place, keeping key order and comments; declined changes are remembered. On a terminal it
is the wizard (`tui::wizard`, a pure state machine); otherwise plain lines.

Every `config.json` key is described once, in `schema::TOP` (type, default, what it does, an
example): `config.schema.json` and the key reference in `config.md` (`config_guide::text`) are both
made from it, and a test fails where a field of `config::File` is missing there. Both files sit in
`$RELAY_HOME` only: Relay writes nothing into a harness's skills or instructions. `/config <request>`
mails the agent row under the cursor (`mcp::deliver`, as the reader's notes go) to read `config.md`,
edit `config.json` and validate it against the schema; MCP stays for messaging only.
`rl doctor` names a config that does not load and each regex that is none.

An expectation of a harness that fails where it is used is noticed (`rl_detect::drift::notice`) with
a stable check id, kept in `drift/events.json` with the harness and Relay versions, redacted. The
footer shows the latest; `rl doctor` lists all; `/report` posts one as a GitHub issue only on your
yes. The same screen (`tui::report`, posting in `report.rs`) reports a bug in Relay, with what
`rl doctor` says unless it is unticked.

## Tests

Tests never touch the real `~/.relay`, `~/.claude`, `~/.codex` or `~/.gemini` (they set
`RELAY_HOME`, `HOME`, `CLAUDE_CONFIG_DIR`, `CODEX_HOME`). Codex's daemon is a stand-in
(`fixtures/stand-in-codex-daemon`); tests against the real CLIs are `#[ignore]`. CI runs
`cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
`cargo test --workspace` and the install checks.

## The README's pictures

`scripts/demo-stage` builds Relay and stages a made-up machine in a temp dir: stand-ins for
`claude`, `codex` and `agy`, projects `moonbase` (with a worktree), `pixel-pets` and `relay`, and
`PATH` cut down so no real harness runs. `scripts/screenshots` captures the list in tmux to SVG
(`scripts/ansi2svg.py`); `scripts/demo-video` records the GIF (`scripts/record.py`, needs
`rsvg-convert` and `ffmpeg`). Both fail if a real path shows up in a frame.
