# Peek: a clearer pane you answer from

## Why

Most looks at a session are to answer it ("use 3000", "go on"). Today that means attaching,
typing, `ctrl+\` back. Peek already shows what the session said; it should also take the answer.
And the pane itself is hard to read: no border, every line dimmed, no scrolling.

## What

Peek stays a full-width pane under the list (about 2/5 of its height, as today; the user chose
this over a floating 60% or 80% window, to keep the list in view).

- **Border.** A box around the pane; its top edge carries the session's name, harness and state;
  the border takes the state's colour (amber needs you, blue working, red failed, dim idle).
- **Colour.** The session's own lines at full brightness; only Relay's own words ("nothing on its
  screen yet", errors) stay dim.
- **Scroll.** `pgup`/`pgdn` scroll the pane; peek asks the harness for more lines than it shows.
  Moving to another session starts at the bottom again.
- **Reply, inside the pane.** While peek is open on a session that takes mail, the box runs down
  around the prompt line: the prompt reads `reply to <name> ›`, and its mark and cursor take the
  session's state colour. Typing goes there (the user's call: an open peek already names the
  session). Closing peek drops the box; the prompt is the usual start-an-agent line again.
  ```
  ╭─ fix the login · claude · needs input ─────────────────╮
  │  Which port should the app talk to — 3000 or 8080?      │
  ├─────────────────────────────────────────────────────────┤
  │ › reply to fix the login: use 3000▌                     │
  ╰─ ↑↓ session · pgup/pgdn scroll · enter send · esc ──────╯
  ```
- **Keys while open.** Text + `enter`: sent to the session as mail (the same path as `ctrl+g`'s
  notes, `Harness::notify`); the line clears; the footer says how it went (`Notified`).
  Empty line + `enter`: attach, as on the list. `esc`: clears the line if it has text, else closes
  peek. `↑↓` move to another session (the line's text stays, now aimed at the new one, the label
  saying so). One key jumps to the next session that needs you (key: builder's call, from the
  free ctrl keys).
- **Where mail can't help.** A shell (no mail): no reply box; typing starts an agent as today. A
  session whose hooks say it waits on a permission prompt (`waiting_for: "permission prompt"`):
  the line says `attach to approve` and `enter` attaches.

## Approaches

1. The bottom line, retargeted while peek is open, without visual change. One editor; too easy
   to mistake where the text goes.
2. A second editor inside the pane, with drafts per session. Very explicit; two sets of key
   behaviour to keep alike, and drafts forgotten on sessions you moved past.
3. **Chosen:** one editor (the bottom line), drawn inside the pane's box and coloured by the
   session while peek is open. As explicit as 2, with one editor.

## Non-goals

- A floating window over the list.
- Typing into a session's screen: replies are mail, as everything Relay sends.
- Approving permission prompts from outside (no documented way).

## Left to the builder

The exact key for "next that needs you"; how many lines to fetch for scrolling; the separator
drawing where the box meets the line; tests in `tui/tests.rs` for the box, the label and each
`enter`/`esc` case; README keys table and the peek paragraph.
