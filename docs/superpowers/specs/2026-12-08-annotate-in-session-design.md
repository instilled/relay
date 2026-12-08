# Annotate in session: ctrl+g on an agent's last reply

## Why

Today, to comment on what an agent said, you copy part of its reply, paste
it into the prompt, quote it and type your comment, once for each part. The
goal is to stop doing that by hand. While attached to a session you press
`ctrl+g`, Claude's or Codex's last reply opens in Relay's reader, you mark
passages and comment on them (drag or `v`, then `c`), and `s` puts it all in
the input box, **unsent**, for you to edit and send.

A spike (PR #258, first commits) proved the loop live in Claude 2.1.339,
Codex 0.174.0 and agy 1.5.26.

## Goals

- `ctrl+g` in every Claude session, wherever it runs, and in every Codex
  and agy session Relay starts or attaches.
- Through stable contracts only (the harness rule): the harness's own
  external-editor key and its documented end-of-turn hook. Relay never
  reads the screen and never types into the session.
- One step of its own in `rl setup`, opt-in, saying what it changes and how
  to undo it.

## Non-goals

- Gemini CLI: not supported (agy replaced it).
- Earlier replies: no harness documents a source for them. Only the last
  reply is offered.
- Mail: the notes go into the prompt, not to the session as relay mail.

## Anti-goals

- A `ctrl+g` that ever loses your draft, or opens Relay's reader on a file
  that isn't a harness prompt. Anything else goes to your own editor.
- A change you can't see or undo.

## What the spike established

| | ctrl+g reads | prompt file | last reply |
|---|---|---|---|
| Claude | `$VISUAL` (before `$EDITOR`); `settings.json` `env` sets it, per session or for the user | `/tmp/claude-host-*/claude-prompt-<uuid>.md` | `Stop` hook: `last_assistant_message` (documented) |
| Codex | `$VISUAL`, then `$EDITOR` (documented) | `~/.codex/editor/.tmp*.md` | `Stop` hook: `last_assistant_message` |

- What the editor saves goes back into the input box, unsent. With no
  changes, the draft stays as it was.
| agy | `$EDITOR` only | `$TMPDIR/jetski-prompt-*.txt` | none documented: `Stop` has no response text, but it does carry `transcriptPath` (documented); the transcript's lines are not |

- agy (spike): the last `"source":"MODEL","type":"PLANNER_RESPONSE"` line's
  `content` in the transcript is the reply. The spike guessed the newest
  transcript; the design takes this session's from its own `Stop` hook.
- `codex -c …` makes Codex run without its shared background server, so
  Codex's reply must come from Relay's `Stop` hook, not `notify`.
- Claude's "Show last response in external editor" setting did nothing.

## Approaches considered

1. **The harness's editor key (`ctrl+g`) with Relay as the editor.**
   Picked: it uses only documented contracts and reuses the reader whole.
2. **Paste into the input box when you attach.** Rejected: it means typing
   into the session (the harness rule), and Relay can't see a menu or
   permission prompt the paste would land in.
3. **Freeze and annotate the live screen.** Rejected: it reads the screen,
   only covers what's visible, and captures wrapping and box-drawing
   characters along with the text.

## Design

### Profile data (each harness's YAML)

A new `annotate` block in `detect/claude.yaml` and `detect/codex.yaml`; any
harness without one gets no annotate. Callers never branch on a harness's
name: they go through `Harness::annotate()`.

```yaml
annotate:
  editor: VISUAL                      # the variable its ctrl+g reads
  prompt: ["claude-prompt-*"]         # globs on the prompt file (name, or a path ending)
  reply: last_assistant_message       # the field of its end-of-turn hook payload
  via: user-settings                  # how the editor is set: user-settings | attach-env
```

Codex: `prompt: [".codex/editor/*"]`, `via: attach-env`.

### Recording the reply (`hook.rs`)

- On the end-of-turn event, when the profile names `annotate.reply` and the
  payload carries it as a non-empty string, the hook writes it to
  `replies/<agent>/<pid>.md`. `<pid>` is the agent's process: the hook
  already looks it up and keeps it in the session's state. The write is
  atomic (temp file, then rename). Like every hook, it never fails and never
  prints.
- A session that ends (`Heard::Ended`) loses its reply file. Each write also
  removes reply files whose pid is no longer running.

**agy: an exception to the harness rule (pending your OK).** agy's `Stop`
hook gives no reply, but it does give this conversation's `transcriptPath`.
The hook keeps that path as `replies/agy/<pid>.path`, and `rl edit` reads
the reply from that transcript:
- Only the last line that has exactly `source: "MODEL"`,
  `type: "PLANNER_RESPONSE"` and a non-empty string `content` counts.
- Anything else (no such line, a line that doesn't parse, a missing file)
  falls back to your own editor and is noted as drift, so `rl doctor` and
  `rl report` show it. A new agy version can only switch annotate off, never
  show the wrong text. Like the nudge exception, it stays behind
  `Harness::annotate()`.
- The profile says `reply: {transcript: ..., source: MODEL, type:
  PLANNER_RESPONSE, field: content}`, `editor: EDITOR`,
  `prompt: ["jetski-prompt-*"]`, `via: attach-env`. agy has no settings
  `env`, so it only gets annotate in sessions Relay starts or attaches.

### `rl edit <file>` (the editor)

1. Match `file` against each profile's `annotate.prompt`. On a match,
   find the nearest ancestor process that is that agent (`agent_among`)
   and its `replies/<agent>/<pid>.md`.
2. Found: run the reader on its own (`tui::edit`) on that reply. Not
   found, or no match: run your own editor on `file` and wait for it.
   "Your own editor" is `$RL_EDITOR`, else the `VISUAL`/`EDITOR` value Relay
   replaced (kept in the setup record, below), else `$EDITOR` if it isn't
   Relay, else `vi`.
3. In the reader:
   - The header names it as a reply: `<harness> · last reply ·
     <project> ⎇ <branch>`, with the age.
   - The footer reads `s puts notes in the prompt · q leaves it as it was`.
   - Keys that make no sense for a reply are off: `t` (pick a target), `w`
     (other copies), `/open`, the picker. Those are list-only.
   - `s` writes the drafts into `file`: each one as `> ` + the quote, a
     blank line, the note, a blank line. Whatever the prompt already held
     goes after them. Then it exits. No drafts: `s` says so and stays.
   - `q` or `esc` exits without touching `file`.
4. Drafts are kept per reply: the store key is the reply file plus a hash
   of its content. Coming back to the same reply keeps your drafts, and a
   new reply starts clean. Drafts that were sent are cleared.

### Setting the editor

- **Claude (`via: user-settings`).** `rl setup` writes
  `env.VISUAL = "'<rl>' edit"` into the user's `~/.claude/settings.json`
  (`$CLAUDE_CONFIG_DIR/settings.json` if set). Relay's own `--settings`
  file for the sessions it holds gets the same, so held sessions have it
  whatever the user file says. This is a new kind of setup `Part`,
  `Editor`: `need` / `apply` / `remove` over that one key, leaving the rest
  of the file as it is. If a `VISUAL` was there before, `apply` records it
  in Relay's setup record so it can be restored and used as the fallback.
- **Codex (`via: attach-env`).** There's no global file for this. Relay sets
  `VISUAL="'<rl>' edit"` in the environment of each Codex terminal it starts
  or attaches (`attach/native.rs`, held start), and passes your previous
  `VISUAL`/`EDITOR` on as `RL_EDITOR`. Codex started outside Relay doesn't
  get it, and the step says so.
- Both apply only once the step is accepted (`config.json`
  `setup.annotate: true`), and both are undone by declining it or by `rl
  setup --remove`.

### The setup step

A wizard step of its own, after "What setup changes": **"Annotate with
ctrl+g"**, with the cursor on yes; `space` toggles it and `enter` goes on.
Its text:

> **ctrl+g annotates the agent's last reply.** In a Claude or Codex session,
> ctrl+g opens what it last said in Relay's reader: mark a passage, `c` to
> comment, `s` to put your notes in the prompt (not sent).
>
> **What it changes**
> - Claude: sets `env.VISUAL` to `rl edit` in `~/.claude/settings.json`. Every
>   Claude session, and the commands Claude runs, sees that `VISUAL`. Any
>   file that isn't a Claude or Codex prompt opens in your own editor
>   (`<what Relay found>`).
> - Codex and agy: Relay sets their editor variable (`VISUAL`, `EDITOR`) for
>   the sessions it starts or attaches. Nothing is written.
> - Each session's last reply (agy: where its transcript is) is kept by
>   Relay's hooks under `~/.relay/replies/`, until the session ends.
>
> **To undo:** run `rl setup` and untick this step, or `rl setup --remove`.
> Either one takes `env.VISUAL` back out of `~/.claude/settings.json`, or
> puts back the one you had.

- `rl setup --yes` and `--check` treat it like the other parts:
  `claude/annotate`, declinable via `setup.declined`.
- The step's `id` is `<harness>/annotate`.

### Docs

- README: a line under the reader.
- ARCHITECTURE: the Reader bullet, plus a setup table row.
- `config.md` / `config.schema.json`: `setup.annotate`.
- `^h` help grid: `ctrl+g` (in a session).

## Testing

- Unit:
  - prompt-file matching per profile;
  - `prompt_text` layout, including a draft and a phrase quote;
  - reply recording (field present, empty or missing; the pid's file);
  - the `Editor` part's need/apply/remove on `settings.json`, including a
    previous `VISUAL` that is kept and restored;
  - the wizard step's toggle and decline;
  - fallback editor selection.
- Reader-alone (`tui::edit`) tests in the existing reader test harness:
  - `s` writes the prompt file and exits;
  - `q` leaves it unchanged;
  - drafts are kept for the same reply and cleared for a new one.
- Live, by hand, recorded in the PR: Claude and Codex, attached through
  `rl`, the full loop.

## Left to the builder

- Exact names: `Harness::annotate()`'s return type, the `Editor` part's
  shape, the setup record's field for the previous `VISUAL`.
- Where `tui::edit` shares setup with the list (`App::new` is heavy: a
  lighter constructor is fine).
- Whether the hook's pid comes from the state file or a fresh lookup.
