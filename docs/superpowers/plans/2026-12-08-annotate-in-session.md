# Annotate in Session Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Pressing `ctrl+g` in a Claude, Codex or agy session opens that session's last reply in Relay's reader. You mark passages and comment on them, and `s` puts the quotes and comments in the session's prompt, unsent.

**Architecture:** Each harness's own external-editor key starts `rl edit <prompt-file>`. Relay's end-of-turn hooks keep each session's last reply under `~/.relay/replies/`, keyed by the agent's pid. `rl edit` finds the agent it runs under and opens the reader on its own (`tui::edit`) on that reply. `s` writes into the prompt file and exits; anything else goes to the user's own editor. Each harness's facts are data in its profile YAML (`annotate:`), reached through `Harness::annotate()`. `rl setup` has a step of its own that sets Claude's `env.VISUAL` in user settings. Codex and agy get the variable in the terminals Relay starts or attaches.

**Tech Stack:** Rust 2024 workspace (`rl`, `rl-detect`, `rl-core`, `rl-session`), ratatui/crossterm, serde_json/serde_yaml, tokio.

**Spec:** `docs/superpowers/specs/2026-12-08-annotate-in-session-design.md`

**Starting point:** this branch has spike code (`code/rl/src/annotate.rs`, `tui::edit`, `App::edit_into`, `notes_into_prompt`, `Command::Edit`). Reuse what fits and delete the rest: `rl edit --record`, the agy newest-transcript guess, the hard-coded file names, `~/.relay/spike`.

## Global Constraints

- Harness rule: never read a harness's screen, never type into it. Callers never branch on a harness's name; per-harness facts live in `detect/*.yaml` under `annotate:`. The only exception is agy's transcript, and it reads **only** the path the session's own `Stop` hook gives.
- A hook never fails, never prints, and finishes within `WITHIN` (`hook.rs`).
- `s` writes the prompt file as, per draft: `> ` + each quote line, a blank line, the note, a blank line. Whatever the file held comes after. Trailing whitespace is trimmed. `q` and `esc` never touch the file.
- Supported: `claude` (`via: user-settings`, `editor: VISUAL`), `codex` (`via: attach-env`, `editor: VISUAL`), `antigravity`/agy (`via: attach-env`, `editor: EDITOR`, reply from its transcript). No Gemini CLI; another branch is removing it.
- Config is strict (unknown keys rejected). New keys: `setup.annotate: bool` (default `false`) and `setup.editor_was: Option<String>`.
- The setup step's `id` is `<harness>/annotate`. Its title is "Annotate with ctrl+g", and its text is the spec's, verbatim.
- Gates before every push: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`.

## Review Focus

1. **A prompt file of a harness other than the parent agent** (Claude running inside a Codex shell): `rl edit` must use the nearest agent ancestor whose profile's `prompt` matches the file. Otherwise it falls back to your editor and never shows the wrong reply. Test in Task 3.
2. **No reply yet** (first `ctrl+g` before any turn ended) **or reply file gone:** your own editor opens on the file, and the draft is untouched. Test in Task 3.
3. **`VISUAL` was already set by the user** (`env.VISUAL` in `settings.json`, or in the shell): it is kept in `setup.editor_was`, used as the fallback, and restored by remove/decline. Relay's own `'<rl>' edit` is never recorded as "was". Test in Task 4.
4. **agy transcript drift** (missing file, a line that doesn't parse, no matching line, `content` not a string): your editor opens and a drift event is noted. Never partial text. Test in Task 2.
5. **`rl edit` on a non-prompt file** (`git commit` from a Claude Bash tool, `crontab -e`): it goes straight to your own editor, with the exit status passed on. Test in Task 3.

---

### Task 1: Profile `annotate` block and `Harness::annotate()`

**Files:**
- Modify: `code/rl-detect/src/registry.rs` (`Profile`, its YAML parsing and validation)
- Modify: `code/rl-detect/src/harness.rs` (trait `Harness`; each impl)
- Modify: `detect/claude.yaml`, `detect/codex.yaml`, `detect/antigravity.yaml`
- Test: the existing tests module in `registry.rs` / `harness.rs`

**Interfaces:**
- Produces (in `rl_detect::registry`):
  ```rust
  pub struct Annotate { pub editor: String, pub prompt: Vec<String>, pub reply: Reply, pub via: Via }
  pub enum Reply { Field(String), Transcript { path_field: String, source: String, kind: String, field: String } }
  pub enum Via { UserSettings, AttachEnv }
  impl Annotate { pub fn is_prompt(&self, file: &Path) -> bool }
  // Profile gains: pub annotate: Option<Annotate>
  ```
- Produces (trait): `fn annotate(&self) -> Option<&Annotate>;`

YAML shapes:
- claude: `annotate: {editor: VISUAL, prompt: ["claude-prompt-*"], reply: last_assistant_message, via: user-settings}`
- codex: `{editor: VISUAL, prompt: [".codex/editor/*"], reply: last_assistant_message, via: attach-env}`
- antigravity: `{editor: EDITOR, prompt: ["jetski-prompt-*"], reply: {transcript: transcriptPath, source: MODEL, type: PLANNER_RESPONSE, field: content}, via: attach-env}`

`prompt` globs: a pattern with no `/` matches the file name; one with `/` matches the end of the path. `*` is the only wildcard. Comment each YAML block the way the other blocks are commented (what was seen live on 2026-12-08: version and file path).

- [ ] **Step 1:** Write failing tests.
  - `annotate_parses_for_claude_codex_agy`: load the built-in registry and assert each `Annotate` value above. `sh` has `None`.
  - `is_prompt_matches`:
    - claude matches `/tmp/claude-host-501/claude-prompt-ab.md`, not `/tmp/x.md`;
    - codex matches `/Users/u/.codex/editor/.tmpab3iC9.md`, not `/Users/u/.codex/other/.tmp.md`;
    - agy matches `/var/folders/T/jetski-prompt-123.txt`.
  - `bad_annotate_rejected`: an unknown `via` and an unknown key are errors.
- [ ] **Step 2:** `cargo test -p rl-detect annotate` — FAIL (no `Annotate`).
- [ ] **Step 3:** Implement the types, parsing (strict), `is_prompt`, the YAML, and `annotate()` for every `Harness` impl (from its profile).
- [ ] **Step 4:** `cargo test -p rl-detect` — PASS.
- [ ] **Step 5:** Commit: `Profiles say how ctrl+g reaches a harness's editor and its last reply`.

### Task 2: Replies kept by Relay's hooks

**Files:**
- Create: `code/rl/src/store/replies.rs` (+ `pub mod replies;` in `store/mod.rs`)
- Modify: `code/rl/src/hook.rs` (`hook_event`)
- Test: in `replies.rs`, and `code/rl/tests/hook.rs`

**Interfaces:**
- Consumes: `Annotate`, `Reply` (Task 1); `Harness::annotate()` through the profile in `hook.rs`'s registry.
- Produces (in `crate::store::replies`):
  ```rust
  pub fn dir(home: &Home, agent: &str) -> PathBuf                 // ~/.relay/replies/<agent>
  pub fn record(home: &Home, agent: &str, pid: u32, a: &Annotate, payload: &Value) -> io::Result<bool>
  pub fn forget(home: &Home, agent: &str, pid: u32)
  pub fn sweep(home: &Home, agent: &str, alive: impl Fn(u32) -> bool)
  pub fn reply(home: &Home, agent: &str, pid: u32, a: &Annotate) -> Result<String, Unread>
  pub enum Unread { None, Drift(String) }                         // None: nothing kept; Drift: what was off
  ```
  `record` with `Reply::Field(f)` writes the string field to `<pid>.md`. With `Reply::Transcript { path_field, .. }` it writes the payload's path field to `<pid>.path`. Both writes are atomic (`rl_detect::drift::write_atomic`). An empty or missing field writes nothing and returns `false`. `reply` reads `<pid>.md`, or follows `<pid>.path` and takes the **last** transcript line whose `source`/`type` equal the profile's and whose `field` is a non-empty string. Anything else is `Unread::Drift`.

- [ ] **Step 1:** Failing tests in `replies.rs`:
  - `record_field_writes_md` (payload `{"last_assistant_message":"hi"}`, so `reply == Ok("hi")`);
  - `record_empty_writes_nothing`;
  - `transcript_last_model_response` (three JSONL lines; the last MODEL/PLANNER_RESPONSE `content` wins; a later USER line is ignored);
  - `transcript_drift_cases` (missing file; a garbage line at the end is skipped; no matching line → `Drift`; `content: 5` → `Drift`);
  - `sweep_removes_dead_pids`;
  - `forget_removes_both_files`.
- [ ] **Step 2:** `cargo test -p rl replies` — FAIL.
- [ ] **Step 3:** Implement `replies.rs`.
- [ ] **Step 4:** Wire it into `hook_event`:
  - On an event the profile tells as `Told::Stands { status: Status::Idle, .. }` with `annotate` set, call `record` with the agent pid. Use the known state's pid, else `agent_pid`; when the event's `asks_pid` doesn't already cover it, add the end-of-turn event to the pid lookup. Then call `sweep` with a `kill(pid, 0)` liveness check.
  - On `Heard::Ended`, call `forget`.
  - Errors are swallowed, as everywhere in `hook.rs`.
- [ ] **Step 5:** Test in `tests/hook.rs`, `stop_hook_keeps_the_last_reply`: run `rl hook claude Stop --user` with a payload holding `last_assistant_message`. Under the existing test harness for the agent pid, assert the file is under `replies/claude/`.
- [ ] **Step 6:** `cargo test -p rl` — PASS. Commit: `A turn's end keeps the session's last reply for ctrl+g`.

### Task 3: `rl edit` and the reader on its own

**Files:**
- Rewrite: `code/rl/src/annotate.rs`
- Modify: `code/rl/src/main.rs` (`Command::Edit { file: PathBuf }`; drop `--record`)
- Modify: `code/rl/src/tui/mod.rs` (`edit`), `tui/app.rs` (`edit_into`), `tui/reader/mod.rs` (`notes_into_prompt`), `tui/reader/draw.rs` / `keys.rs` (edit mode)
- Test: `code/rl/src/annotate.rs` tests; `code/rl/src/tui/reader/tests.rs`

**Interfaces:**
- Consumes: `Annotate::is_prompt` (Task 1); `replies::reply`, `Unread` (Task 2); `crate::hook::{processes, agent_among}`; `rl_detect::drift::notice` for `Unread::Drift`.
- Produces:
  ```rust
  pub async fn edit(home: &Home, file: &Path) -> Result<()>              // annotate.rs
  pub fn prompt_text(had: &str, notes: &[Note]) -> String                // annotate.rs (spike's, kept)
  pub fn own_editor_cmd(env: &dyn Fn(&str) -> Option<String>, was: Option<&str>) -> String
  pub async fn edit(home: &Home, reply: &Path, into: &Path, harness: &str) -> Result<()>  // tui::edit
  ```
  `own_editor_cmd` order: `RL_EDITOR`, then `was` (`setup.editor_was`), then `VISUAL`, then `EDITOR`, then `vi`. It skips any value containing `" edit"` that names an `rl` binary (Relay's own). `edit` exits with the editor's status.

Behaviour of `edit`:
1. Load the registry. Walk the process ancestors (nearest first). For each one whose command line names a profile's bin (`agent_among` per profile with `annotate`), the first whose `annotate.is_prompt(file)` holds is the agent.
2. Read `replies::reply`. On `Ok(text)`, copy it to `replies/read/<agent>-<sha256(text)[..12]>.md` (unchanged if it exists, so drafts stay with the same reply) and run `tui::edit`. On `Unread::Drift(why)`, notice the drift (harness, check `annotate.reply`, `why`), then use your own editor. On `Unread::None` or no agent, use your own editor.

Reader in edit mode (`app.edit_into.is_some()`):
- The header's first line is `<harness> · last reply` plus the age, and `<project> ⎇ <branch>` from the agent's cwd when known.
- The `notes → …` line reads `s puts notes in the prompt · q leaves it as it was`.
- `t`, `w`, `ctrl+p`, `/open` say `not here: ctrl+g annotates the last reply`.
- `s` with drafts writes `prompt_text`, marks them sent and quits; with none, it says `no notes yet · v or a drag picks, c writes a note`.

- [ ] **Step 1:** Failing tests in `annotate.rs`:
  - `prompt_text_quotes_then_notes_then_draft` (two notes, a multi-line quote, a draft `"typed"`; exact expected string);
  - `own_editor_order` (each fallback level; Relay's own value skipped);
  - `agent_for_nested_prompt` (a fake process table, claude under codex, with a claude prompt file → claude);
  - `non_prompt_file_has_no_agent`.
- [ ] **Step 2:** Failing tests in `reader/tests.rs`, using the existing App test fixture with `edit_into` set:
  - `edit_s_writes_prompt_and_quits`;
  - `edit_q_leaves_prompt`;
  - `edit_s_without_drafts_stays`;
  - `edit_t_is_refused`;
  - `edit_drafts_kept_for_same_reply_path`.
- [ ] **Step 3:** `cargo test -p rl annotate edit_` — FAIL.
- [ ] **Step 4:** Implement it. Delete the spike's `record`, `agy_reply`, `prompt_of` and `AGENTS`.
- [ ] **Step 5:** `cargo test -p rl` — PASS. Commit: `rl edit: ctrl+g opens the last reply; s puts the notes in the prompt`.

### Task 4: The setup step

**Files:**
- Modify: `code/rl-detect/src/setup.rs` (`Part::Editor`, `What::Editor`)
- Modify: `code/rl-detect/src/harness.rs` (`setup()` returns `Part::Editor` for `via: user-settings` profiles)
- Modify: `code/rl-detect/src/claude.rs` (`settings_json` takes `annotate: Option<&str>` and adds `env.VISUAL`)
- Modify: `code/rl/src/config.rs` (`SetupPrefs.annotate`, `SetupPrefs.editor_was`), `code/rl/src/setup.rs`, `code/rl/src/schema.rs`
- Modify: `code/rl/src/tui/wizard/{model,view}.rs` (a new `Step::Annotate`; `STEPS = 7`)
- Test: `rl-detect` setup tests, `code/rl/src/tui/wizard/tests.rs`, `code/rl/src/setup.rs` tests

**Interfaces:**
- Consumes: `Annotate`, `Via` (Task 1).
- Produces:
  ```rust
  Part::Editor { path: PathBuf, var: String, value: String }   // ~/.claude/settings.json (or $CLAUDE_CONFIG_DIR/settings.json)
  What::Editor  // id(h) == "<h>/annotate"; Display "ctrl+g annotate"
  ```
  - `need`: `Missing` when `env.<var>` isn't `value`.
  - `apply`: sets it, keeping the rest of the file, and returns the previous value if it wasn't Relay's.
  - `remove`: deletes the key, or restores `setup.editor_was` when given one.
  - `value` = `"'<rl>' edit"` (shell-quoted like the hook commands).

Rules:
- The wizard shows `Step::Annotate` after `Changes`, titled "Annotate with ctrl+g", with the spec's text verbatim. `<what Relay found>` is `editor_was`, else `$VISUAL`, else `$EDITOR`, else `vi`.
- `space` toggles and `enter` goes on. Yes applies every harness's `Part::Editor` and sets `setup.annotate = true`. No sets it `false`, adds `<h>/annotate` to `declined`, and removes any existing entry. `Part::Editor` never appears in the Changes list.
- `rl setup --yes` applies it unless declined. `--check` reports it. `--remove` removes it, restores `editor_was` and clears `setup.annotate`.
- `held_argv`'s Claude settings file has `env.VISUAL` when `setup.annotate`.
- The wizard's numbering, its tests and `^h` show 7 steps.

- [ ] **Step 1:** Failing tests:
  - `editor_part_need_apply_remove` (a temp `settings.json` with other keys kept; a prior `VISUAL` returned by `apply` and restored by `remove`);
  - `relay_value_never_recorded_as_was`;
  - `wizard_annotate_step_after_changes` (step order, title, the toggle sets `annotate` and `declined`);
  - `setup_yes_applies_annotate_unless_declined`;
  - `setup_remove_restores_visual`;
  - `held_claude_settings_have_visual_when_on`;
  - `config_rejects_unknown_setup_key_still`.
- [ ] **Step 2:** Run them — FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** `cargo test --workspace` — PASS. Commit: `rl setup: a step of its own turns on ctrl+g annotate, says what it changes and how to undo it`.

### Task 5: The editor variable for Codex and agy terminals

**Files:**
- Modify: `code/rl/src/attach/native.rs` (`start`, `hold`: an `env: &[(String, String)]` parameter into `Spec.env`)
- Modify: `code/rl/src/tui/mod.rs:589,596` and other `native::hold`/`start` callers
- Modify: `code/rl/src/spawn.rs` (holder `Command` at `:207`: `.envs(...)`)
- Create: `pub fn annotate_env(home: &Home, profile: &Profile, rl: &Path) -> Vec<(String, String)>` in `code/rl/src/annotate.rs`
- Test: `annotate.rs` tests

**Interfaces:**
- Consumes: `Annotate.via`, `Annotate.editor` (Task 1); `SetupPrefs.annotate`, `editor_was` (Task 4).
- Produces: `annotate_env`, which returns `[(editor, "'<rl>' edit"), ("RL_EDITOR", <the user's VISUAL/EDITOR as found now>)]` when `via == AttachEnv` and `setup.annotate`, else empty. `RL_EDITOR` is omitted when nothing is found, or when the value is Relay's own.

- [ ] **Step 1:** Failing tests:
  - `attach_env_for_codex_and_agy_when_on` (codex gets `VISUAL`, agy gets `EDITOR`, claude gets nothing);
  - `attach_env_empty_when_off`;
  - `rl_editor_carries_users_editor`.
- [ ] **Step 2:** FAIL.
- [ ] **Step 3:** Implement, and pass the env at every `native::hold`/`start` call that runs a harness, and at the holder spawn for held sessions. Callers get the profile from the row's harness: no name checks.
- [ ] **Step 4:** `cargo test --workspace` — PASS. Commit: `Codex and agy terminals Relay runs get ctrl+g annotate`.

### Task 6: Docs, help, schema; live check

**Files:**
- Modify: `README.md` (one line under the reader), `docs/ARCHITECTURE.md` (Reader bullet; setup table row; `replies/` in the store layout), `code/rl/src/config_guide.rs` / `config.md` source and `config.schema.json` source (`setup.annotate`, `setup.editor_was`), `code/rl/src/tui/help.rs` (`ctrl+g annotate (in a session)`)
- Delete: the spike notes in the PR body; `~/.relay/spike` is the user's to remove (say so in the PR)

- [ ] **Step 1:** Update the docs and help, plus the schema test if one pins the keys.
- [ ] **Step 2:** Run the gates: `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace` — all green.
- [ ] **Step 3:** Live, in a private tmux (`tmux -L annot`), with a release build run from the worktree and `RELAY_HOME` pointed at a temp dir, so the user's `~/.relay` and `~/.claude` stay untouched. Run Claude with `--settings` from `claude::write_settings`. Check `ctrl+g` → reader → `v`, `c`, `s` → the prompt holds the quote; and `q` keeps the draft. Run Codex and agy via `native::start` env (or the same env by hand). Record the results in the PR body.
- [ ] **Step 4:** Commit `Docs: ctrl+g annotate`, push, and update PR #258's title and body. It is no longer a spike: say what it does, the setup step, how to undo it, the agy exception, and the live results.
