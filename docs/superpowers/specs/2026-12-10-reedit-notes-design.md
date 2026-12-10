# Re-edit a note, and move by paragraph — design

## Why

Changing a note you already wrote is hard: `e` exists but only finds the
note after `v` + `j`/`k`, and is counterintuitive. In the ctrl+g prompt
reader (`rl edit`) it is worse: once `s` puts a note in the prompt, changing
it there is not possible — the prompt keeps the old wording.

## Goals

- `c` on a paragraph that already has a note edits that note (its text in
  the box, cursor at the end), instead of starting a second note.
- `ctrl+j`/`ctrl+k` and `↓`/`↑` move a paragraph cursor (the existing block
  cursor), one block at a time, even with nothing picked yet (it starts at
  the block on top of the pane). Plain `j`/`k` keep scrolling a line
  without a cursor, stepping blocks with one, as today.
- In `rl edit`, saving a changed note that is already in the prompt
  (state Sent) replaces its old `> quote` + text in the prompt file at once,
  in place. Everything else in the prompt is left as it is.

## Non-goals

- Re-sending an edited note that was already mailed to a session (the
  list's reader on a file): editing it there changes it locally, as today.
- Reworking how a draft becomes a prompt block (`annotate::prompt_text`).

## Approaches

- **A — replace in place (picked).** Render the note's old block exactly
  as `prompt_text` wrote it, find it in the prompt file, swap in the new
  rendering. Not found (you reworded it by hand): the new block goes at the
  top, and the footer says the old one is still there.
- B — strip and rebuild every block Relay wrote. Rejected: it has to guess
  what in the prompt is yours, and a wrong guess loses your text.

The prompt is written when the edit is saved, not on `s`, so the prompt and
the reader never disagree, even if you leave without `s`.

## Decided by Claude (correct me)

- `x` on a note that is in the prompt also takes its block out of the
  prompt, by the same find-and-replace (with nothing).
- Where a paragraph has more than one note, `c` edits the first on it.
- `e` stays as a quiet alias for the new `c`; the footer shows `c note` /
  `c edit` depending on whether the paragraph has one.
- Help (`tui/help.rs`) and the reader's footer hints updated to match.

## Left to the builder

- Sharing one "render a note as a prompt block" function between
  `prompt_text` and the replace, so the two cannot drift.
- Tests in `tui/reader/tests.rs` and `annotate.rs` for each behaviour above.
