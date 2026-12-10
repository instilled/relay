# Peek reply Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The peek pane gets a state-coloured box, full-brightness text and scrolling, and while it is open on an agent the box wraps the prompt line so a typed line + `enter` is mailed to that session; `ctrl+n` jumps to the next session that needs you.

**Architecture:** All in the TUI (`code/rl/src/tui`). The pane stays where `draw.rs:418` lays it out (full width, under the list); the box is drawn by hand around the pane, the separator under the list (`seps[1]`), the line and the separator under it (`seps[2]`). The reply reuses the one command line (`self.cmd`) and mails through `crate::mcp::deliver`, exactly as `/config` does (`slash.rs` `ask_config`). No harness, store or MCP change.

**Tech Stack:** Rust, ratatui, crossterm, tokio tests in `code/rl/src/tui/tests.rs`.

**Spec:** `docs/superpowers/specs/2026-12-09-peek-reply-design.md`

## Global Constraints

- Replies are mail (`mcp::deliver`, from `mcp::FROM_LIST`, harness `"relay"`): never typed into a session's screen.
- One editor: the reply is `self.cmd`; no second line, no per-session drafts.
- A `/…` line stays a command while peek is open (never mailed).
- The box is only where the pane is drawn (`pane_h(list height) > 0`); where it is not, the line is the start-an-agent line as today.
- Colours only from `theme.rs`; the border's colour is the row's state colour (`theme::state(r.state)` foreground, no bold).
- Before each commit: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`.
- No attribution lines in commits.

## Review Focus

1. A `/colour red` typed with peek open on an agent runs the command; nothing is mailed. → test in Task 3.
2. Peek open but the terminal too short for the pane (`pane_h` = 0): no box, typing + `enter` starts an agent as today, never mails. → test in Task 3.
3. A reply of several lines (`shift+enter`) arrives with its newlines. → test in Task 3.
4. `enter` on an empty line with peek open attaches, as without peek. → test in Task 3.
5. Text typed on an agent, then `↓` to a shell: the box goes, the text stays, and `enter` would start a shell — the label must say so before it happens. → test in Task 4 (the box and label follow the cursor).

---

### Task 1: The boxed, bright pane

**Files:**
- Modify: `code/rl/src/tui/peek.rs` (`draw_peek`)
- Test: `code/rl/src/tui/tests.rs` (the `pane` helper at ~2870 and the peek tests after it)

**Interfaces:**
- Produces: `pub fn edge(r: &Row) -> Style` in `peek.rs` — `theme::state(r.state)` with its foreground only (no bold); idle/finished/stopped → `theme::dim()`. Tasks 3–4 colour the reply box with it.

- [ ] **Step 1: Rewrite the `pane` test helper and the first peek test for the box**

`pane(app)` returns the rows from the one starting `╭─` through the one starting `╰─`, each with a leading `│ `/`│` and trailing `│` stripped, trailing spaces trimmed. In `space_peeks_at_the_session_and_the_cursor_moving_peeks_at_the_next`:
```rust
assert!(p[0].starts_with("╭─ fix the login · claude · needs input ─"), "{p:?}");
assert!(p[0].ends_with('╮'));
assert_eq!(p[1..p.len() - 1], ["ab12cd34 is at work", "step 2 of 3"]);
assert!(p.last().unwrap().starts_with("╰─"), "closed in the pane: no reply box yet");
```
Add a test `the_peek_box_is_coloured_by_state_and_its_lines_are_not_dim` that draws to a `ratatui::backend::TestBackend` buffer (as other style tests in `tests.rs` do, else build one) and asserts: the `╭` cell's fg is `theme::NEEDS` for `NATIVE`; the cell of `a` in "ab12cd34" has no `Modifier::DIM`; the `…` placeholder before an answer does have `DIM`.

- [ ] **Step 2: Run, expect FAIL** — `cargo test -p rl peek` fails on the `╭─` prefix.

- [ ] **Step 3: Draw the box in `draw_peek`**

Top edge: `╭─ <title> · <harness> · <words>[ · to read <file>] ─…─╮`, title bold, rest in `edge(r)`; sides `│` in `edge(r)`, content inset one column each side; bottom edge `╰─…─╯` in `edge(r)` on the pane's last row (Task 4 drops it while replying). The session's lines `Line::raw` (no dim); Relay's own words (`quiet`: "…", "nothing on its screen yet", `Peek::Nothing`) stay dim. `pane_h` gives the outer height; the body is that minus 2. Keep `peek_h` = body rows.

- [ ] **Step 4: Run** `cargo test -p rl peek` — PASS; then the full gates.

- [ ] **Step 5: Commit** — `git commit -am "Peek: a box in the session's state colour, its lines at full brightness"`

---

### Task 2: Scrolling the pane

**Files:**
- Modify: `code/rl/src/tui/peek.rs` (`Peeking`, `ask_peek`, `peeked`, `draw_peek`), `code/rl/src/tui/keys.rs` (`key_list`)
- Test: `code/rl/src/tui/tests.rs`

**Interfaces:**
- Produces: `Peeking.back: usize` — lines scrolled up from the bottom; `const HISTORY: usize = 200` — lines asked of the harness.

- [ ] **Step 1: Failing test** `pgup_and_pgdn_scroll_the_peek_and_moving_on_starts_at_the_bottom`: a held session whose screen (or a `claude logs` stand-in, as the existing fixture's) gives 40 numbered lines; open peek, settle; `press(PageUp)` → the pane's last body line is no longer the 40th and the list cursor did not move (`app.peek_row()` key unchanged); `press(PageDown)` back → last body line is line 40; scroll up, `press(Down)`, settle → `app.peek.unwrap().back == 0`.

- [ ] **Step 2: Run, expect FAIL.**

- [ ] **Step 3: Implement.** `ask_peek` asks `HISTORY.max(peek_h)` lines. `draw_peek` shows the window ending `back` lines above the bottom, clamped so it never scrolls past the first line. In `key_list`, while `self.peek.is_some()` and a pane is drawn, `PageUp`/`PageDown` change `back` by the body height (`peek_h`) instead of paging the list. `peeked` keeps `back` for the same key; a different key (the cursor moved) resets it to 0. Add `pgup/pgdn` "to scroll (peek)" to `help.rs` (`Id::PeekScroll`).

- [ ] **Step 4: Run** — PASS, gates.

- [ ] **Step 5: Commit** — `"Peek scrolls: pgup/pgdn while it is open, back to the bottom on another session"`

---

### Task 3: A line typed in peek is mailed to the session

**Files:**
- Modify: `code/rl/src/tui/peek.rs` (new fns), `code/rl/src/tui/act.rs` (`run_line`)
- Test: `code/rl/src/tui/tests.rs`

**Interfaces:**
- Consumes: `crate::mcp::{Recipient::of_row, deliver, FROM_LIST, Harnesses}`, `super::app::Done::said`, `self.work`, as `slash.rs::ask_config` uses them.
- Produces (in `peek.rs`):
  - `pub fn reply_to(&self) -> Option<&Row>` — `Some` iff peek is open, a pane is drawn (`pane_h(self.list_h.get()) > 0`), and the row under the cursor is `RunKind::Agent`.
  - `pub fn waits_on_permission(r: &Row) -> bool` — `matches!(r.state, NeedsInput | Blocked)` and `r.summary` contains `"permission"` (hooks set it to `"permission prompt"`, `detect/claude.yaml:50`, `detect/codex.yaml:47`).
  - `fn send_reply(&mut self, text: String)` — mails `text` to `reply_to()`; flashes `deliver`'s `Ok` words, or `"reply not sent: {e}"`.

- [ ] **Step 1: Failing tests**

`a_line_typed_in_peek_is_mailed_to_the_session`: `app.harnesses = |_| None`; `on(NATIVE)`; space; `typed("use 3000")`; Enter; `app.finish().await`; `mail::waiting(&f.home, "s-1")` has one message, `from == "you"`, `text == "use 3000"`; `app.cmd.is_empty()`; flash `Some("sent to fix the login")`; no new session started (rows count unchanged).

`a_reply_keeps_its_lines`: as above with `typed("a")`, `key_with(Enter, SHIFT)`, `typed("b")` → text `"a\nb"`.

`a_command_in_peek_is_still_a_command`: peek open on `NATIVE`, `typed("/colour red")`, Enter → no mail for `s-1`, the row's colour is red in `app.config.list`.

`no_pane_no_reply`: list area too short for the pane (draw at 100×12 so `pane_h` is 0, or set `app.list_h` to 6) — peek open on `NATIVE`, `typed("hello")`, Enter → no mail; the line went to `run_line`'s start path (assert as the existing start-agent test does, e.g. flash/started row).

`enter_on_an_empty_line_in_peek_attaches`: peek open on `NATIVE`, Enter → same outcome as the existing attach test for `NATIVE` (no mail).

`a_permission_prompt_is_attached_to_not_mailed`: set the `NATIVE` row's `summary = Some("permission prompt".into())` in `app.rows`; peek; `typed("yes")`; Enter → no mail; flash `"it waits on a permission prompt · enter on an empty line attaches to approve"`; the line keeps `"yes"`.

- [ ] **Step 2: Run, expect FAIL.**

- [ ] **Step 3: Implement.** At the top of `run_line`, after the `/` check: if `reply_to()` is `Some(r)`, then if `waits_on_permission(r)` flash the line above and return (line kept); else `cmd.clear()` and `send_reply(text)` with the untrimmed line minus surrounding blank lines. Shells and projects fall through to today's start path.

- [ ] **Step 4: Run** — PASS, gates.

- [ ] **Step 5: Commit** — `"Peek takes a reply: a line typed while it is open goes to the session as mail"`

---

### Task 4: The box wraps the prompt

**Files:**
- Modify: `code/rl/src/tui/draw.rs` (the main draw at ~410–435, `bottom_lines`, `command_rows`), `code/rl/src/tui/peek.rs` (`draw_peek` drops its bottom edge while replying)
- Test: `code/rl/src/tui/tests.rs`

**Interfaces:**
- Consumes: `reply_to`, `waits_on_permission`, `edge` (Tasks 1, 3).

- [ ] **Step 1: Failing test** `the_peek_box_wraps_the_prompt_while_it_takes_a_reply` at 100×30:
  - peek on `NATIVE`, line empty: the pane has no `╰─` of its own; the row under it starts `├─` and ends `┤`; the line row starts `│ ❯ ` and contains `reply to fix the login` (dim); the row under the line starts `╰─ ↑↓ session · pgup/pgdn scroll · enter attach · esc close ─` and ends `╯`.
  - `typed("use 3000")`: the line row contains `❯ use 3000`, its right end `reply to fix the login`; the bottom edge reads `╰─ ↑↓ session · pgup/pgdn scroll · enter send · esc clear ─`.
  - the `❯` cell's fg is `theme::NEEDS`.
  - `press(Down)` onto `HELD` (a shell): no `├─`/`╰─ ↑↓` rows; the line row starts ` ❯ use 3000` with the accent `❯` and its usual right label (the text kept).
  - permission (summary as in Task 3), line empty: the line row contains `attach to approve: it waits on a permission prompt`.

- [ ] **Step 2: Run, expect FAIL.**

- [ ] **Step 3: Implement.** When `reply_to()` is `Some(r)`: `draw_peek` draws top + sides only; `seps[1]` is `├─…─┤` in `edge(r)`; the line area gets `│` at its first and last column in `edge(r)`, and `bottom_lines` renders into the inner width with `❯` in `edge(r)`, the empty-line placeholder `reply to <title>` (or the permission words) dim, and the right label `reply to <title>` instead of `detected().label()`; `seps[2]` is `╰─ <keys> ─…─╯` in `edge(r)` with the two key texts above. Otherwise everything draws as today. `<title>` is `Names::title(r)`.

- [ ] **Step 4: Run** — PASS, gates.

- [ ] **Step 5: Commit** — `"While peek takes a reply its box wraps the prompt, in the session's colour"`

---

### Task 5: `ctrl+n`, the next that needs you; docs

**Files:**
- Modify: `code/rl/src/tui/keys.rs`, `code/rl/src/tui/peek.rs` (or `act.rs`), `code/rl/src/tui/help.rs`, `README.md` (peek paragraph ~line 147, keys table ~186), `docs/PRODUCT-ROADMAP.md` (drop "Reply from the peek pane" from Next)
- Test: `code/rl/src/tui/tests.rs`

**Interfaces:**
- Produces: `pub fn next_needing(&mut self)` — moves the cursor to the next visible session row after it (wrapping) whose state is `NeedsInput` or `Blocked`; none → flash `"nothing needs you"`. Peek, if open, follows as it does for any cursor move.

- [ ] **Step 1: Failing test** `ctrl_n_goes_to_the_next_that_needs_you`: with the fixture's needs-input row(s) and others, from a working row `key_with(Char('n'), CONTROL)` lands on the first needing row below, again wraps; with none needing (set states), flash `"nothing needs you"` and the cursor stays. Also works with text on the line (ctrl+n is not a line key).

- [ ] **Step 2: Run, expect FAIL.**

- [ ] **Step 3: Implement** in `key_list` (`(Char('n'), CONTROL)`), help entry `ctrl+n` "to go to the next that needs you" (`Id::NextNeeding`). README: rewrite the peek paragraph — the box, its colour, scroll, typing a reply (mail, as ctrl+g's notes), `enter` on an empty line attaches, `esc` clears then closes, shells take no reply, a permission prompt needs attaching; keys table rows for `ctrl+n` and `pgup/pgdn` in peek. Roadmap: remove the shipped Next item.

- [ ] **Step 4: Run** — PASS, gates.

- [ ] **Step 5: Commit** — `"ctrl+n goes to the next session that needs you; README and roadmap for the peek reply"`
