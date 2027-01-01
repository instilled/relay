# Coordinated topics: one coordinator, many sessions, several machines

Status: draft, for review. Nothing here is built.

## Why

A large piece of work runs for hours or days across many sessions. Today you are its coordinator:
you start each session, notice when one finishes or waits, and carry results between them. Claude
Projects does this for Claude, in the cloud. Relay should do it for every harness, on your own
machines: you talk to one coordinator, it starts and steers the other sessions, and you step in only
where you are needed.

## What you see

A **topic** is already "a piece of work that spans projects", with a view of its own. This adds a
coordinator to one. ("Project" stays what it is in Relay: a repository and its worktrees.)

```
moonbase-migration · 5 · 1 needs you                       (topic view, ctrl+s)
 ◆ coordinator       claude  idle         waiting on api, tests          4m
 needs you
  ● schema           codex   needs input  run the migration?    studio   2m
 working
  ● port /launches   claude  working      3 of 7 handlers                1m
  ● test suites      agy     working                            studio   6m
 to review
  ● client           codex   idle         PR #41, build ok      #41      9m
 queued · 1 · done · 3                                      (dim, folded)
```

- `/coordinate <what you want done>` in the topic view starts a coordinator for the topic under the
  cursor, or for a new one. `/coordinate` on a session's row makes that session its topic's
  coordinator.
- You talk to the coordinator as to any session: attach, or answer from its peek. You can do the same
  with any other session in the topic.
- `space` on the topic's header shows its log: what was started, sent, reported and closed.
- `/pause` on the header stops new starts and stops waking the coordinator; running sessions carry
  on. `/resume` undoes it.
- Topics without a coordinator stay exactly as they are.

## Step 1: one machine, no daemon

### Roles and states

- **Coordinator:** one per topic, of any harness whose `notify` can wake an idle session (`Woken`,
  `Now`, `Queued`, `Nudged`). That is asked of the `Harness` interface, never of a harness's name.
  Best kept in the harness's background: an attached or foreign-terminal session may hear of mail
  only at its next turn.
- **Worker:** every other session in the topic, whoever started it.
- A worker is **open**, **to review** or **done**. Open ones show under their live state (needs you,
  working, idle). The coordinator marks the other two; so can you.

### Tools

Added to `rl mcp`. Each is a tool of its own, so you can allow them one by one.

| tool | who | does |
| --- | --- | --- |
| `topic_start(task, harness?, name?, cwd?, branch?)` | coordinator | starts a worker, or queues it at the limit; `branch` gives it a new worktree |
| `topic_status()` | all | the topic's sessions: address, harness, state, mark, folder, PR |
| `topic_read(session)` | coordinator | its last reply where Relay keeps it, else its peek |
| `topic_mark(session, review \| done \| open, note?)` | coordinator | sets its mark |
| `topic_stop(session)` | coordinator | stops it; never removes it |
| `topic_memory(text?)` | all read, coordinator writes | the topic's memory |
| `send_same_topic(to, text)` | all | `send`, refused outside the topic |

Membership and role are proven as `send_same_project` proves a project (`Mcp::proven`): from the
server's environment or the id the harness puts on the call, and otherwise refused. A caller cannot
claim to be the coordinator.

`topic_start` takes no harness flags, so a coordinator cannot give a worker more permissions than
your own harness settings give any session.

### The limit

- At most `limit` workers are open at once, default 4, set per topic (`/limit 6`). The coordinator
  does not count. Further starts queue, oldest first.
- Every open worker counts, idle ones too. Waking an idle one therefore never exceeds the limit, and
  the coordinator has a reason to close what is finished. Marking one `review` or `done` frees its
  place and starts the next.
- Mail to a closed worker reopens it if there is a place, else it is refused with the reason.
- You are never refused: a session you file in the topic yourself may exceed the limit.
- The limit covers what goes through Relay. An agent can still run its harness directly in a shell.

### Reports

Relay tells the coordinator; it does not rely on a worker remembering to.

| what happens | the coordinator gets |
| --- | --- |
| a turn ends | `<worker> finished a turn`, with the start of its last reply where Relay has it |
| a worker waits for approval or an answer | `<worker> needs the person`; it cannot approve |
| a worker ends | `<worker> ended` |
| a queued worker starts | nothing; `topic_status` shows it |

- These are mail from `relay`, a sender no agent may use (as with `you`).
- A worker that mailed the coordinator in the same turn has reported: no second message.
- Reports within 5 seconds of each other go as one, so four workers finishing together wake the
  coordinator once.
- Antigravity has no permission event, so a blocked Antigravity worker is not reported in step 1.
  Its row says what Relay knows today.

**Who does the work without a daemon.** The worker's own hook. After writing its state, `rl hook`
starts `rl topic settle <topic>` detached and returns within its 1.5 s. `settle` takes the topic's
lock, writes reports, wakes the coordinator and starts what is queued. It is idempotent, and the list
also runs it while open.

**What this misses:** a crash, a kill, a reboot, or anything else that fires no hook, until the list
is open or another session in the topic fires one. Step 2 closes this.

### Workers talking to each other

- `send_same_topic` works between any two sessions in the topic, and each message is in the log.
- Two workers may exchange 20 messages without a word from you or the coordinator. The next is
  refused, telling the sender to ask the coordinator, who is told too. Any message from you or the
  coordinator to either resets the count.

### Coordinator context

The coordinator's conversation will be compacted or replaced. What matters is kept outside it:

```
~/.relay/topics/<slug>/
  topic.json    name, coordinator, limit, paused, marks, queue
  brief.md      what you asked for; yours to edit
  memory.md     what the coordinator wrote down
  log.jsonl     starts, sends, reports, marks
  lock
```

- Its first prompt is a short fixed text (its job, its tools, "wait for mail, do not poll") and the
  brief. Workers get the brief, the memory and their task.
- `/coordinate` on another row moves the role; the new one starts from these files.
- Membership stays `ListPrefs::topic_of`, which `carry` already moves when a woken Claude becomes a
  new session. `topic.json` names sessions by mail key and follows `mail::now`.
- `Config::save` is atomic but not locked, and several `settle` and `rl mcp` processes will now write
  it. Changes to it need a lock around read and write.
- A topic with a coordinator lives until you end it (`/end`), even when empty. Ending it deletes no
  session.

## Step 2: `rl-node`, several machines

One optional process per machine. It runs `settle` on a timer and on file changes, retries mail, and
puts Relay on your tailnet. **The rule: `rl` never needs it for anything local.** It has no state but
files, and killing it loses nothing.

```
rl ── files ── rl-node ── Unix sockets ── rl-tailnet (Go, tsnet) ══ tailnet ══ other machines
```

- **`rl-tailnet`** joins the tailnet as `relay-<machine>`, asks Tailscale who is calling, and passes
  bytes. It knows nothing of Relay. In: it connects to `rl-node` and writes one JSON line (machine
  id, name, login, tags), then the raw stream. Out: it reads `{"to": "relay-studio"}`, dials, then
  the raw stream. `rl-node` starts and stops it.
- **Setup:** `rl node up` shows the Tailscale login link. `rl node pair studio` asks; you confirm on
  `studio`. Pairs are kept by Tailscale's stable machine id, not by name, and work both ways.
- **Requests:** list, start, send, read, stop, attach, settle. Anything else is refused. There is no
  shell, but starting an agent lets it run code there: pairing is the trust decision, and the prompt
  must say so.
- **Addresses:** `studio/api`. `/` cannot occur in a session's name, so step 1's addresses need no
  change.
- **Mail:** written to `outbox/<machine>/`, sent when that machine answers, removed once it confirms.
  The receiver keeps message ids for 7 days, as it keeps mail, so a retry is delivered once.
- **Attach:** a held session's socket protocol passes through unchanged. Sessions in a harness's own
  background (`claude attach`, `codex resume`) run on a terminal the far `rl-node` opens.
- **A topic lives on one machine**, its coordinator's, ideally one that is always on. Others hold only
  their sessions. When a machine sleeps, its sessions pause and the topic shows it as away.
- **Versions:** the first line carries the build. Builds that differ refuse each other and say which
  machine to update.

### Why a Go helper

| option | verdict |
| --- | --- |
| **tsnet in a helper** | chosen: gives identity and the login link directly, builds static for all four release targets without a C toolchain |
| `libtailscale` by FFI | puts a Go runtime in a Rust process, needs cgo in the musl builds, and its C header has no direct identity call |
| `tailscale` (Rust) | its README calls it unstable and insecure, and it only relays; swap it in once that changes |
| SSH | keys, remote login and paths on every machine, and mail still needs something to retry it |

## What the helper test showed

2027-01-01, throwaway code: a 126-line helper (`tailscale.com` v1.106.8), two nodes on one Mac against
Tailscale's own test control server, stand-ins for `rl-node`, and the real `rl` and `rl-session`.

| checked | result |
| --- | --- |
| login link reported; restart without a new login | yes; up again in 0.4 s |
| caller identified; unpaired caller refused | yes |
| mail delivered; reply lost, then retried | 130–270 ms the first time; one copy |
| unmodified `rl attach` to a held session on the other node | works: input, size and `ctrl+\` |
| typing echo | median 6.1 ms, the same as local |
| helper killed while attached | session survives |
| far machine frozen | the dial gives up at the 10 s limit set |
| size and memory | 21–23 MB (8 MB gzipped); 35–39 MB resident |

What it changes in the design:

- tsnet sends its logs to Tailscale by default. The helper must set `TS_NO_LOGS_NO_SUPPORT=true`.
- After a dropped link, `rl attach` says "the session holder went away", which is wrong for a remote
  session. It needs its own ending, and should reconnect.
- A machine can look up and not answer. `send` must use the outbox and return at once, not wait on
  the dial.

**Not tested:** the real Tailscale service, two physical machines, a connection through NAT or
Tailscale's relays, sleep and wake, login expiry, and attaching to a harness's own background
session. The first five need a run on two real machines **before step 2 is planned**. Step 1 depends
on none of them.

## Errors

- A start that fails is reported to the coordinator with the harness's words and frees its place. It
  is not retried.
- If the coordinator ends, `settle` carries it on where its harness can. If that fails, the topic's
  header says `no coordinator` and needs you; workers carry on and their reports wait.
- A coordinator that cannot be woken: the header says so, and reports wait in its inbox.
- A pause or the limit never holds back a message from you.

## Testing

- `settle` as a function of files: reports, merging, queue, limit, two at once, a run killed midway.
- Role and membership refusals for each harness's way of being known.
- End to end with the stand-in CLIs for Claude, Codex and Antigravity, as coordinator and as worker.
- Step 2: two nodes against Tailscale's test control server in CI, as in the helper test.

To check live before building on it: whether Claude's `StopFailure` hook reports usage limits; that a
Claude coordinator idle for over an hour (its waiter's limit) is still woken; that Codex's background
`Stop` hook may start a detached process.

## Not in this

Schedules, a web or phone view, several people in one topic, a topic shared between two coordinators,
approving a worker's prompt from the coordinator, and copying files between machines (use git).

## Build order

1. Topic files, lock, `settle`, reports.
2. Tools, roles, limit and queue.
3. The topic view, `/coordinate`, the log, pause and end.
4. The two-machine run of the helper.
5. `rl-node` and pairing; then remote list, mail, start and attach.

1–3 are useful alone and ship first.

## To decide

1. **A topic with a coordinator, not a new kind of thing called a project.** Proposed because Relay
   already uses both words; the view is the same either way.
2. **Every open worker counts toward the limit, idle ones too.** Simple and strict. Counting only
   working ones allows more sessions, but waking idle ones can then exceed it.
3. **The coordinator may mark work done by itself.** Proposed: yes for `done`, and it uses `review`
   for anything with a PR or a decision for you.
