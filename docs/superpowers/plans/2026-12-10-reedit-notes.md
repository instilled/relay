# Re-edit notes and move by paragraph — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `c` on a paragraph with a note edits it; ctrl+j/k and ↑↓ move a paragraph cursor; in `rl edit`, changing or deleting a note already in the prompt rewrites it there.

**Architecture:** A pure find-and-replace on the prompt text in `annotate.rs`, sharing one block renderer with `prompt_text`. Reader keys in `tui/reader/keys.rs`; the prompt rewrite is an `App` method in `tui/reader/mod.rs` next to `notes_into_prompt`, called after a note is saved (`key_note`) or deleted (`delete_note`).

**Tech Stack:** Rust, ratatui/crossterm, tokio tests.

**Spec:** `docs/superpowers/specs/2026-12-10-reedit-notes-design.md`

## Global Constraints

- All paths below are under `code/rl/src/`.
- Before each commit: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` (run from the repo root). A clippy warning is a CI error.
- Comment style matches the file: short doc comments in plain words, as the surrounding code does.
- No backward-compat paths.

## Review Focus

- A prompt where the harness trimmed trailing whitespace / the note block is the last thing in the file (no `\n\n` after it): replace and delete must still find it. (Task 1 test `replace_finds_the_last_block`.)
- Two notes with the same quote: only the block with the old text is replaced. (Task 1 test `replace_touches_only_the_matching_block`.)
- ↓ with nothing picked starts the cursor at the block on top, not block 0 of the file. (Task 2 test.)
- Editing a *draft* in `rl edit` must not touch the prompt file. (Task 3 test.)
- Editing a sent note in the list's reader (not `rl edit`) must not write any file but the notes store. (covered: Task 3 only acts when `edit_into` is set; assert in Task 3 test 4.)

---

### Task 1: Prompt block render, replace and remove

**Files:**
- Modify: `annotate.rs` (`prompt_text` and its tests)

**Interfaces:**
- Produces: `pub fn prompt_block(n: &Note) -> String` — the `> quote` lines, a blank line, the trimmed text; no trailing newline. `prompt_text` uses it (output unchanged: blocks joined by `"\n\n"`, then `had`).
- Produces: `pub fn prompt_swap(had: &str, old: &Note, new: Option<&Note>) -> Option<String>` — `had` with the first occurrence of `prompt_block(old)` replaced by `prompt_block(new)`; with `new == None`, the block removed together with the `"\n\n"` that follows it (or, if none follows, the `"\n\n"` before it), so no double blank lines are left. `None` when the old block is not in `had`.

- [ ] **Step 1: Failing tests** in `annotate.rs` tests (use the existing `note(quote, text)` helper):
  - `prompt_text_is_its_blocks`: `prompt_text("typed", &[a, b]) == format!("{}\n\n{}\n\ntyped", prompt_block(&a), prompt_block(&b))`.
  - `prompt_swap_replaces_in_place`: had = `prompt_text("typed", &[a, b])`; new = b with text "changed"; result == `prompt_text("typed", &[a, new])`.
  - `prompt_swap_removes`: same had, `new = None` for a → `prompt_text("typed", &[b])`; for b → `prompt_text("typed", &[a])`.
  - `replace_finds_the_last_block`: had = `prompt_text("", &[a])` (no trailing text); swap a→a' gives `prompt_text("", &[a'])`; remove gives `""`.
  - `replace_touches_only_the_matching_block`: two notes with quote "same", texts "one"/"two"; swapping the "two" one changes only it.
  - `prompt_swap_none_when_reworded`: had = "hand-written"; returns `None`.
- [ ] **Step 2:** `cargo test -p rl annotate::` — fails to compile (no `prompt_block`/`prompt_swap`).
- [ ] **Step 3:** Implement both; rewrite `prompt_text` on `prompt_block`.
- [ ] **Step 4:** `cargo test -p rl annotate::` — passes, incl. the existing `prompt_text_*` tests.
- [ ] **Step 5:** Commit `annotate: one block renderer; swap or remove a note's block in a prompt`.

### Task 2: Paragraph cursor and `c` edits the paragraph's note

**Files:**
- Modify: `tui/reader/keys.rs` (`key_file`, new `fn para(r: &mut Reader, by: isize)`)
- Modify: `tui/reader/draw.rs` (footer hints, ~line 389–420)
- Modify: `tui/help.rs` (`Id::ReaderMove` / `Id::ReaderNote` lines, and the test that asserts them, if any)
- Test: `tui/reader/tests.rs`

**Interfaces:**
- Consumes: `Reader::note_here()`, `Reader::block_on_top()`, `Reader::show_block`, `Sel::on`, and the existing `edit_note()` (unchanged; it already loads the note under the selection into the box).

Behaviour:
- In `key_file`, before the `_ if ctrl => {}` arm: `ctrl+j` and `KeyCode::Down` → `para(r, 1)`; `ctrl+k` and `KeyCode::Up` → `para(r, -1)`. Remove `Down`/`Up` from the `j`/`k` arms (plain `j`/`k` unchanged).
- `para`: no selection → `Sel::on(block_on_top)` (no step on the first press); else a single-block selection on `cursor ± by`, clamped to the blocks. Then `show_block`.
- `c` with a selection: if `r.note_here()` is `Some`, call `self.edit_note()`; else open a new note as today. `e` stays bound to `edit_note`.
- Footer, selection branch: `"↑↓ paragraph"`, `"j/k extend"`, then `"c edit"` when `r.note_here().is_some()` else `"c note"`; drop `"e edit"`. Non-selection branch: `"j/k scroll"` → keep, add `"↑↓ paragraph"` after it.
- `help.rs`: `Id::ReaderMove` keys `"↑↓ ]/[ o / w"`; text unchanged.

- [ ] **Step 1: Failing tests** in `tui/reader/tests.rs`:
  - `down_picks_the_paragraph_on_top_then_moves_by_one`: `opened(&f)`; scroll so top isn't 0 (`press Char('j')` ×N until `block_on_top()` > 0, record `b0`); `press Down` → `sel == Sel::on(b0)`; `press Down` → `Sel::on(b0+1)`; `app.key(ctrl+k)` → `Sel::on(b0)`; `app.key(ctrl+j)` → `Sel::on(b0+1)`.
  - `c_on_a_paragraph_with_a_note_edits_it`: `draft(&mut app, "first")` pattern on the top block (but on `opened`, the list reader: use `v`,`c`,typed,Enter); then `press Down` (cursor on block on top again → it has the note); footer (`shown`) contains `"c edit"`; `press Char('c')`, `typed("!")`, Enter → `the_notes(&f)` has 1 note with text `"first!"`.
  - Update `a_note_on_blocks_picked_by_keys_is_kept_shown_edited_and_deleted` only if it breaks.
- [ ] **Step 2:** `cargo test -p rl tui::reader` — new tests fail.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** `cargo test -p rl` — all pass (fix any snapshot/footer assertions that changed on purpose).
- [ ] **Step 5:** Commit `reader: ↑↓ and ctrl+j/k move by paragraph; c on a noted paragraph edits its note`.

### Task 3: `rl edit` rewrites the prompt when a note in it changes or goes

**Files:**
- Modify: `tui/reader/keys.rs` (`key_note` Submit arm, `delete_note`)
- Modify: `tui/reader/mod.rs` (new `App` method by `notes_into_prompt`)
- Test: `tui/reader/tests.rs`

**Interfaces:**
- Consumes: `crate::annotate::prompt_swap` (Task 1).
- Produces: `fn prompt_swap_note(&mut self, old: &Note, new: Option<&Note>)` on `App` (in `mod.rs`, `pub(super)`): no-op unless `self.edit_into` is `Some` and `old.state == State::Sent`. Reads the prompt file; on `Some(text)` writes it; on `None` with `new = Some(n)`, writes `prompt_text(&had, &[n])` (new block on top). Then says, exactly:
  - replaced: `"note changed in the prompt"`
  - removed: `"note deleted from the prompt"`
  - not found, edit: `"note put in the prompt · its old wording is still there"`
  - not found, delete: `"note deleted · its text is still in the prompt"`
  - write error: `"not written to the prompt: {e}"`
- In `key_note`: when the box is `editing: Some(id)`, clone the stored note before `save_input`; on `Ok`, find the note by id in `r.notes` (reloaded) and call `prompt_swap_note(&old, Some(&new))` if its text changed. In `delete_note`: clone the note before deleting; on `Ok`, `prompt_swap_note(&old, None)`. A sent note edited stays `Sent`.

- [ ] **Step 1: Failing tests** in `tui/reader/tests.rs` (use `editing`, `draft`, `reply_notes`):
  - `edit_changing_a_note_in_the_prompt_replaces_it`: `draft("why early?")`, `s` (prompt now `"> # Plan\n\nwhy early?\n\ntyped"`); open `editing(&f)` again (same reply → same notes, Sent); `press Down`, `press Char('c')`, `typed("!")`, Enter → prompt file == `"> # Plan\n\nwhy early?!\n\ntyped"`; flash `"note changed in the prompt"`; `app.quit` false.
  - `edit_deleting_a_note_in_the_prompt_takes_it_out`: as above, then `Down`, `x` → prompt == `"typed"`; flash `"note deleted from the prompt"`.
  - `edit_a_reworded_note_goes_on_top`: after `s`, overwrite the prompt with `"hand-written"`; reopen; `Down`, `c`, `typed("!")`, Enter → prompt == `"> # Plan\n\nwhy early?!\n\nhand-written"`; flash says `"its old wording is still there"`.
  - `edit_changing_a_draft_leaves_the_prompt`: `draft("x")`; `Down`, `c`, `typed("y")`, Enter → prompt still `"typed"`.
  - In the list reader (`opened`), mark a note Sent via `notes::change`, edit it with `c` → the note's text changes; no other file in `f.repo` changed (`git status --porcelain` empty apart from what `fixture` makes — or simply assert `app.edit_into.is_none()` and that the flash is `"note changed"`).
- [ ] **Step 2:** `cargo test -p rl tui::reader` — new tests fail.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Full gates (fmt, clippy -D warnings, test --workspace) pass.
- [ ] **Step 5:** Commit `rl edit: changing or deleting a note already in the prompt rewrites it there`.
