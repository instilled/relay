# Messaging between agents

Relay lets your agents leave each other messages. You don't learn a new command: you ask an agent
in plain words, and it uses Relay's tools.

## How it works

`rl setup` registers a small MCP server, `relay`, with each harness it finds (Claude, Codex,
Antigravity, …). It gives every agent four tools:

| tool | does |
| --- | --- |
| `who` | the sessions it can message, one line each: address (and your name for the row), harness, state, folder. Its own is marked. |
| `send(to, text)` | leaves a message for one of them, by address or by the name you gave the row (`ctrl+r`). A wrong address is an error with close matches. |
| `send_same_project(to, text)` | the same, but refused unless the recipient is in the sender's own project, so that you can [allow it without a prompt](#allow-messages-within-a-project). |
| `inbox` | its waiting messages, oldest first, which it then has read. `inbox(recent: true)` shows again those of the last 7 days and changes nothing: for an agent that lost them (context compacted, client crashed). |

Three more are for the list's reader (`/open`), where you write notes on a file and send them with
`s`: `show(path, note?)` asks you to read a file (relative to the agent's folder): it appears on
the agent's row as `▤ <name> · read me` until you read it, even where Relay would not ask it of
you itself (`reader.ignore`). `notes(path)` lists a file's sent notes
not yet resolved, and `resolve(id, reply?)` marks one done; the reader shows the reply under the
note. The mail itself says everything, so an agent without
these tools can act on it too. Mail from the list is from `you`.

Five are for your [to-do list](../README.md#to-dos), the one `/todo` shows, so you can ask an agent
for what you would do there:

| tool | does |
| --- | --- |
| `todo_add(text, when?)` | puts something on it ("remind me tomorrow to merge this"), formed from the agent's session and its project |
| `todo_list` | all of it, each item with its id |
| `todo_edit(id, text?, when?)` | changes what it says or when it is due (`none`: no time) |
| `todo_done(id, done?)` | ticks it off, or with `done: false` puts it back |
| `todo_delete(id)` | deletes it |

The list is one for all projects, and an agent sees and can change all of it. Each is a tool of its
own, so you can allow `todo_add` and `todo_list` [without a prompt](#allow-messages-within-a-project)
and still be asked about `todo_delete`. Where Relay cannot tell an agent's session (Antigravity in
your own terminal), it passes its own address (`from`), else the to-do names only its project.

Seven are for a [topic with a coordinator](#a-coordinator-and-its-workers).

A message is a file under `~/.relay/mail/` and waits there until the recipient calls `inbox`. How
the recipient learns of it depends on its harness, and `send` says honestly which: `· it will see
it now` only where something wakes it now.

- **Claude** has a mail waiter. `rl setup` adds, beside Relay's other hooks, `rl hook claude Wait`
  on `Stop` and `SessionStart` as an `asyncRewake` hook (Claude's documented "Run hooks in the
  background": it runs in Claude's background, and its exit 2 "wakes Claude immediately even when
  the session is idle", its stderr shown to Claude as a system reminder). So from the end of each
  turn, and from a session's start, a waiter looks for mail every half second; when some comes that
  Claude was not told of, it says `relay mail from <you>: call the relay inbox tool to read it` and
  exits 2, and Claude reads its inbox at once, as the same session. A session's next prompt, a
  tool it runs, a permission prompt or its end disarms the waiter (one waiter a session, the newest
  wins), so it never wakes a busy Claude: the end of that turn tells it instead. The waiter runs
  for at most an hour (`timeout: 3600`; Claude enforces an `asyncRewake` hook's timeout and its
  docs give no maximum: to be confirmed live), and the next turn's end starts another.

  | the Claude session | how it learns | `send` says |
  | --- | --- | --- |
  | idle, its waiter armed (any of the below) | its waiter wakes it now | `· it will see it now` |
  | in Claude's background, idle, no waiter (started before `rl setup`) | stopped (`claude stop`) and carried on in the background with the mail's line as its prompt (`claude --resume … --bg`) | `· woke claude` |
  | in Claude's background, ended | carried on the same way | `· woke claude` |
  | in Claude's background, working | Relay's hooks: at the end of its turn it is kept going one more turn to read the mail | `· claude is busy; it will see it at the end of its turn` |
  | in Claude's background, waiting on you | Relay's hooks, once you answer | `· claude waits on you; it will see it once you answer` |
  | attached from the list, no waiter | Relay's hooks, at your next prompt | `· you are attached to it; it will see it at your next prompt` |
  | open in your terminal, or held by Relay, no waiter | Relay's hooks: each prompt carries a line saying mail waits, and the end of a turn keeps it going to read it | nothing more |

  Carrying a Claude on starts a new background session on the same conversation, under a new id:
  Relay moves your name, pin, colour and place for the old row to the new one and hides the old
  (`ctrl+o` shows it; nothing is removed), and mail for the old one, or sent to it later, reaches
  the new one. Where it could not wake it, `send` says why and, from another Claude, how to wake
  it with Claude's own `SendMessage`. A waiter needs no `ctrl+]`: notes sent from the reader over
  a session you are attached to go through the same `send`, and are said the same way.
- **Codex** is pinged: `send` also runs `codex queue … --resume` on its thread, which queues a turn
  telling it to read its inbox; an idle thread on Codex's daemon wakes up and reads it (`· pinged
  codex`). Codex documents no output that says a resume did not take (a thread open in a TUI run
  with `--no-daemon`, say), so Relay cannot tell that case apart and says `pinged` all the same;
  the queued turn then runs when the thread next does.
- **Antigravity** has no documented way in from outside, so its hooks tell it at its next turn,
  and `rl setup` adds those hooks (`~/.gemini/config/hooks.json`, under the name `relay`):

  | | at your next prompt | at the end of a turn |
  | --- | --- | --- |
  | Antigravity | `PreInvocation` (a turn's first model call) injects a system message (`injectSteps`) | `Stop` answers `decision: "continue"` with a reason, injected as a system message (not when `continuationActive`) |

  The line says `You have N relay message(s) … Call the relay inbox tool to read them`; a turn's
  end keeps it going once for the same mail. `send` says `· antigravity will see it at its next
  turn`, with why it was not nudged, where Relay holds it.

  **The one exception to "Relay never types into a session": the nudge.** An Antigravity session
  that Relay holds (started from the list, `rl new`) is idle and has no other way in, so
  Relay types the mail's line into it, `relay mail from <you>: call the relay inbox tool to read
  it`, and a moment later Enter, through its holder, as an attach sends your keys. Only when all
  of these hold, else it is left to its next turn and `send` says which one did not:
  1. its hooks said last that it is idle (waiting for a prompt): not working, not waiting on a
     permission or a question, and not only its screen's look (`· … next turn (it is busy)`, `(it
     waits on you)`, `(its hooks have not said it is idle)`);
  2. nobody is attached to it now, nor reading over it with `ctrl+]` (`(you are attached to it)`);
  3. nothing was typed into it through Relay's attach in the last 5 seconds (`(something was typed
     into it just now)`);
  4. it was not nudged in the last 30 seconds (`(it was nudged moments ago)`).

  Then `send` says `· nudged antigravity`, and the mail counts as told, so its
  turn's end does not tell of it again. Relay never reads the screen back. One in another
  terminal is never typed into: next turn only (`(Relay does not hold it)`).
- **The rest** (cursor, opencode, shells) find it when they call `inbox`; ask them to.

Replies are messages too: an agent that wants an answer asks for one. Apart from the nudge above,
Relay never types into a session, and it never reads one's screen to act: it uses only the
harness's documented commands and its hooks.

The sender is known automatically in a session Relay holds and in Claude. A Codex agent passes its
own address (`from`, `as`): tell it which row it is if it asks. Relay cannot check that address, so
it takes only one that could be the agent's: a session of its own harness that Relay does not hold
(one it holds knows its own agent). Any other session's address is refused, so no agent reads the
mail of, or writes as, a session of another harness or one Relay holds, and none writes as `you`.

## Allow messages within a project

Claude, Codex and Antigravity can each allow an MCP tool by its name, but not by what it is called
with. So "only in this project" is a tool of its own, `send_same_project`, and Relay does the check.
Allow that one, and `send` (any project) keeps asking. `rl setup` does not write these rules: add
them yourself.

**Claude**, in `~/.claude/settings.json`:

```json
{ "permissions": { "allow": ["mcp__relay__send_same_project"] } }
```

**Codex**, in `~/.codex/config.toml`, below the `[mcp_servers.relay]` that `rl setup` wrote (it keeps
what you add here):

```toml
[mcp_servers.relay.tools.send_same_project]
approval_mode = "approve"
```

**Antigravity**, in `~/.gemini/antigravity-cli/settings.json`:

```json
{ "permissions": { "allow": ["mcp(relay/send_same_project)"] } }
```

An allowed `who` and `inbox` (the same rules with those names) make the whole exchange prompt-free.

A project is what the list groups by: a folder you named, else the git repository with its linked
worktrees, else the session's own folder. The recipient may be of any harness. Relay does not take
the sender's word for its project: Claude, and any session Relay holds, is known by its environment,
and a Codex thread by the id Codex puts on the call. Any other sender (Antigravity in your own
terminal) passes `from`, and is refused unless its `rl mcp` runs in that session's project. Where
Relay cannot tell, it refuses and says to use `send`. A message to another project is refused, not
turned into a `send`.

## A coordinator and its workers

A piece of work that takes many sessions can have one of them run it. Give a
[topic](../README.md#from-the-shell) a coordinator:

```sh
rl topic coordinate moonbase <session>   # its address, as rl ls shows it
```

Relay mails that session its job. Tell it what the topic is for, and write that in
`~/.relay/topics/moonbase/brief.md`, which every worker gets. From then on it starts the other sessions, its
workers, of any harness; those already filed under the topic are its workers too. You talk to it, or to
any worker, as to any session.

| tool | who | does |
| --- | --- | --- |
| `topic_start(task, harness?, name?, cwd?, branch?)` | coordinator | starts a worker on a task, with the brief and the memory; `branch` gives it a new branch in a new worktree (`<repository>/.claude/worktrees/<branch>`). It cannot pass the harness any flags. |
| `topic_status` | all | the topic's sessions: harness, mark, state, open pull request, folder; and what is queued |
| `topic_read(session)` | coordinator | a worker's last reply where Relay keeps it (ctrl+g annotate on), else what it shows now |
| `topic_mark(session, mark, note?)` | coordinator | `done`, `review` (you have to decide something) or `open`. `done` is refused while the worker's branch has an open pull request, as far as `gh` says. |
| `topic_stop(session)` | coordinator | stops a worker, or drops a queued one; never removes it |
| `topic_memory(text?)` | all read, the coordinator writes | what must outlive its conversation |
| `send_same_topic(to, text)` | all | `send`, but refused outside the topic; `to` may be `coordinator` |

- **Reports.** When a worker finishes a turn, needs you, or ends, Relay mails the coordinator, from
  `relay`, and wakes it as any mail does. What happens within 5 seconds is one mail. A turn in which the
  worker wrote to the coordinator itself is not reported, nor is a worker marked `done` or `review`.
  Antigravity has no hook for a question it asks you, so that is not reported. A session that is killed,
  or crashes, fires no hook: it is noticed at the topic's next report.
- **The limit.** At most 6 workers are open at once, idle ones too (`rl topic limit <topic> <n>`). More
  are queued, and start as the coordinator marks others `done` or `review`, or they end. Mail to a closed
  worker opens it again where there is a place. You can file more under the topic yourself.
- **Workers among themselves** may exchange 20 messages; then the coordinator is told, and a message from
  it or you lets them go on.
- **Who is the coordinator** is never taken on a session's word. Relay tells a Claude by its environment,
  a Codex thread by its calls, and any session it holds. An Antigravity in your own terminal cannot be
  told from another, so it can be a worker but not the coordinator: start it with Relay. This is about
  the tools: an agent you let run any shell command can run `rl` as you can.

`rl topic status <topic>` shows how it stands. `pause` starts nothing more and leaves the coordinator
alone until `resume`; `end` takes the coordinator, the brief, the memory and the log away. Neither stops
a session.

To have it work without asking you, allow these as [above](#allow-messages-within-a-project):
`send_same_topic` and `topic_status` for the workers, and for the coordinator the other `topic_*` tools
as well. `topic_start` starts agents, with the permissions your own settings give any session, so allow
it knowingly.

## Use cases

What you type to an agent. Name the other session by what the list shows for it: its name, the name
you gave it, or its folder ("the codex session in moonbase"); the agent calls `who` for the address.

**A review, findings back.**

> Ask the codex session in moonbase to review my uncommitted diff in this repo and send its
> findings back to you. Then fix what it found.

Codex is pinged, reviews and sends back; Claude reads the findings at the end of its turn (the hook
prompts it), or at once if it had gone idle in its background (Relay wakes it).

**A hand-off when something is done.**

> Run the test suite until it passes. When it does, tell the claude session "pixel-pets" to
> rebase on main and rerun its build.

**A planner and workers.**

> You're the planner. Split the migration plan in docs/plan.md into three independent tasks. Send
> one each to the sessions "worker-1", "worker-2" and "worker-3", and ask each to reply when done
> with a one-paragraph summary. Then wait for all three replies in your inbox and write the
> summary to docs/progress.md.

Start the workers first (`claude …` or `codex …` on the list's command line, or `rl new --harness
claude --bg --name worker-1 -- <prompt>`), or name them later with `ctrl+r`.

**Two repos, one API change.**

> I'm changing the `/launches` response in this repo (moonbase): `eta` becomes `eta_unix`. Send
> the codex session in moonbase-app the new shape and ask it to update the client and tell you
> when it's done. Don't merge until it replies.

**Status from everyone.**

> Use who to list the other agents. Ask each one for a two-line status (what it's doing, what
> it's blocked on), then read the replies from your inbox and give me a table.

## Good to know

- Messages are plain text, read only by the recipient. A message is marked delivered only once the
  reply carrying it is written; if that fails, or `rl mcp` dies in between, the next `inbox` gets
  it again. Delivered messages are kept 7 days, then deleted. The hooks' "you have N messages"
  counts only those not yet delivered.
- `who` lists what the list shows: sessions Relay holds, Claude's and Codex's own background
  sessions, and agents in other terminals that Relay's hooks told it of.
- An agent that isn't set up (`rl setup --check`) has no `relay` tools: run `rl setup`, or `/setup`
  in the list. Codex asks you to trust Relay's hook once (`/hooks`); Claude may ask you to review
  it. A Claude session started before `rl setup` added the waiter has none till it starts again.
