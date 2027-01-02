# Coordinated topics, part 1: files, reports, tools

**Goal:** one session coordinates the others in a topic, on one machine, with no daemon. No TUI work
here: that is part 2. At the end, `rl topic coordinate <topic> <session>` and the MCP tools are enough
to run a topic.

**Spec:** `docs/superpowers/specs/2027-01-01-coordinated-topics-design.md`, step 1. Where this plan
settles something the spec left open, this plan wins.

## Rules for all of it

- Every harness: claude, codex and antigravity, as coordinator and as worker. Ask the `Harness`
  interface or the profile; never branch on a harness's name outside its own module.
- No backward compatibility, no fallbacks for older files.
- A hook still prints nothing new, exits 0 and is done within `WITHIN` (1.5 s).
- Topics without a coordinator behave exactly as now, and cost a hook nothing but one look for
  `~/.relay/topics/`.
- No test touches the real `~/.relay`, the real harness settings or a real agent CLI: temp `HOME` and
  `RELAY_HOME`, stand-in CLIs as the existing tests have.
- Gates before each commit: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D
  warnings`, `cargo test --workspace`. Clippy 1.96 flags `clean.rs:107` on main (`nonminimal_bool`);
  leave it, and add `-A clippy::nonminimal_bool` locally.

## Task 1: one locked way to change `config.json`

`cmd.rs`'s `change_list` already reads, changes and writes under `atomic::locked`. `App::change_prefs`,
`mcp.rs`'s `carried` and `store/sessions.rs`'s `forget_kept` do the same without the lock, so two of
them at once lose a change.

- Move it to `config.rs` as `Config::change(home, FnOnce(&mut Config)) -> Result<Config>` and use it in
  all of these, and in `setup.rs` where it loads and then saves. `change_prefs` keeps what it does for a
  file that does not read.
- Check how `atomic::locked` waits. The list must not freeze on a stuck lock holder; if it can, bound it.
- Test: 50 changes from several threads, by both routes, and none lost.

## Task 2: the topic's files (`store/topic.rs`)

`~/.relay/topics/<slug>/`, the slug made from the topic's name as `mail::component` makes a folder from
a key, without regard to case (as topics are matched).

```
topic.json   { name, coordinator: <mail key>?, limit: 6, paused,
               workers: { <mail key>: { harness, mark: open|review|done, note?, turn_ended? } },
               queue: [ { id, task, harness?, name?, cwd, branch?, at } ],
               exchanged: { "<key>|<key>": n } }
brief.md  memory.md  log.jsonl  events/  lock  settling
```

- Sessions are named by **mail key** (`Entry::key`): a hook knows it without asking a harness
  (`mcp::own_keys`). Every read resolves keys through `mail::now`, so a Claude carried on as a new
  session stays the same worker.
- `ListPrefs::topic_of` stays what the view groups by. One function files a session in both places;
  `/topic`, `topic:` on the line, `rl new --topic` and `topic_start` all use it. `settle` reconciles the
  two where a session was filed before its key was known.
- All changes go through `change(home, slug, FnOnce)` under `lock`. Log lines are one append each.
- Folders 0700, files written by `rl_core::atomic`.
- Tests: two writers at once; a carried-on Claude; names that differ only in case; a name that cannot
  leave the folder.

## Task 3: hooks tell, `settle` acts

**The hook**, after its state is written: if its session is a worker or the coordinator of a coordinated
topic (found by `own_keys` in the `topic.json`s), it drops `events/<ts>-<pid>-<n>.json` (key, kind:
`turn-ended | needs | ended`, what it waits for) and starts `rl topic settle <slug>` detached: own
session, no stdio, `own_exe`. Only on a change into that state, not on a repeat.

**`rl topic settle <slug>`** (hidden command), idempotent:

1. Takes `settling` without waiting; taken already, it exits: the holder will see the event.
2. Waits 5 s for more events (`RL_TOPIC_MERGE_MS` for tests), then under `lock` takes all of them.
3. Merges them into one mail to the coordinator, from `relay`, by `mcp::deliver`. One line a worker:
   `<address> finished a turn: <first 300 characters of its last reply>` (from `store::replies` where
   kept), `<address> needs the person: <what>`, `<address> ended`.
   - The coordinator's own events report nothing.
   - A turn in which the worker itself mailed the coordinator is not reported.
   - A worker marked `done` or `review` is not reported.
4. Starts what is queued while there is a place (task 4).
5. Looks for events again before letting go of `settling`, and once more after, so none is left behind.

An event is deleted only once its mail is written. A `settle` killed midway may repeat a report but
never loses one. Paused: events are kept, nothing is sent or started.

- `relay` becomes a reserved sender, refused as `from` where `you` is.
- The coordinator gone (its `ended` event, or not on the list): log it and keep the events. Carrying it
  on by itself is part 2's, with the header that says so.
- Tests: four turns ending together are one mail; a mailed turn is not reported; killed between mail and
  delete; an event dropped while another `settle` finishes; paused; the hook's time with 20 topics.

## Task 4: roles, tools, the limit

In `rl mcp`, each a tool of its own, descriptions written for the agent that reads them:

| tool | who |
| --- | --- |
| `topic_start(task, harness?, name?, cwd?, branch?)` | coordinator |
| `topic_status()` | all in the topic |
| `topic_read(session)` | coordinator |
| `topic_mark(session, mark, note?)` | coordinator |
| `topic_stop(session)` | coordinator |
| `topic_memory(text?)` | all read; the coordinator writes |
| `send_same_topic(to, text, from?)` | all in the topic |

- Who the caller is comes from `proven`'s ways of knowing. A caller known only by the `from` it passes
  may use `send_same_topic`, `topic_status` and reading memory as a worker, **never as the coordinator**.
  A harness whose coordinator cannot be proven is refused by `rl topic coordinate`, saying why.
- `topic_start`: `harness` defaults to the coordinator's own; `cwd` to its folder; `branch` makes a
  worktree with `git worktree add -b` under `<repository>/.claude/worktrees/<branch>`, and a failure
  there starts nothing. Started in the harness's own background where it has one, else held, through the
  same code as `rl new`. No flags can be passed. Its prompt is the brief, the memory, the task, and how
  to report (`send_same_topic` to the coordinator). A harness that is held and takes no prompt at start
  gets its task as mail, and the answer says so.
- **The limit** counts workers marked `open`, idle ones too; default 6. Under `lock`, a place is taken
  before the start and given back if it fails, so two starts at once never pass it. At the limit it
  queues and says so. `review`, `done` and a worker that ended free a place; then `settle` starts the
  next. `send_same_topic` to a closed worker reopens it where there is a place, else is refused. Filing a
  session yourself may pass the limit.
- **`done` and `review`.** `done` is refused for a worker whose branch has an open pull request
  (`prs.rs`, from what it already keeps; no network wait): mark it `review`. The tool's description says
  to use `review` for anything that needs the person's decision.
- **The cap.** Two workers may exchange 20 messages; the 21st is refused and the coordinator told once.
  Mail from `you` or the coordinator to either resets their pairs.
- `topic_read`: the last reply from `store::replies`, else `Harness::peek`.
- Every start, send, report, mark and stop is a line in `log.jsonl` (sends: from, to, first 200
  characters).

Commands: `rl topic coordinate <topic> <session>`, `rl topic status <topic>`, `rl topic limit <topic>
<n>`, `rl topic pause|resume|end <topic>`. `coordinate` mails the session its job (its tools, wait for
mail and do not poll, close what is finished) with the brief, and creates an empty `brief.md` if there is
none. `end` removes the folder and no session.

- Tests: each refusal, for each harness's way of being known; the limit with starts at once; the queue
  after a mark; a failed start; the cap and its reset; end to end with stand-ins: coordinate, start two
  workers of different harnesses, both finish, one mail, mark done, the queued one starts.

## Task 5: words

`docs/messaging.md` (the tools, allowing them without a prompt), `docs/ARCHITECTURE.md` (the files,
`settle`), README's command list, and whatever lists the tools in `setup` or its tests.

## Review focus

1. No worker can act as the coordinator, whatever it passes.
2. No event is lost, and no mail loop: a report never causes a report.
3. Two starts at once never exceed the limit, and a failed start frees its place.
4. A hook is not slower for sessions outside a coordinated topic.
5. A Claude carried on as a new session keeps its role, mark and topic.
