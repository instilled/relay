# Setup in three screens

**Why:** `rl setup`'s wizard is 8 steps; it reads as huge. It is really
three things: choose, watch it apply, learn the keys.

**Goals:** 3 screens; nothing it asks today goes unasked; the quick way
(`tab`) and the scrollback summary unchanged.
**Non-goals:** changing what setup does, `--yes`/`--check`/`--remove`, the
summary.
**Anti-goal:** ctrl+g annotate turned on without its consent text (it
writes `env.VISUAL` into `~/.claude/settings.json`) having been on screen.

## Approaches

1. **One checklist (picked).** Found + Changes + Annotate + Updates become
   one screen of rows; the focused row's details show under the list.
   Applying + Your turn merge; Keys + Now merge.
2. Keep Annotate/Updates as screens, merge only the rest (5 screens):
   still long, and two screens for two yes/nos.
3. Two screens (results on the last screen): too tall for the 24-row
   viewport.

## Design

`Step` is `Choose`, `Applying`, `Ready`; `STEPS = 3`.

1. **Choose — "Set up".** A line of the harnesses (found or not
   installed). Then the checklist: each needy harness's header and its
   changes (as step 2 today, `✓ set up`/`✗ …` lines for the rest), then a
   row `ctrl+g annotate`, then a row `Update automatically`. Space/click
   ticks; ↑↓ (ctrl+k/j) moves; enter applies; `tab` is the quick way;
   `esc`/`q` quits. Under the list, the focused row's details: a change
   row keeps its inline "why"; the annotate row shows the full `ANNOTATE`
   text (plus the hooks-off line); the updates row shows `UPDATES` (plus
   `UPDATES_OFF`). The cursor starts on the first row (the annotate row
   when nothing is needy). Footer shows `tab to set up everything`.
2. **Applying — "Setting up".** The job lines; once done, `✓ all set up`
   / failures, then the "Relay can't do this part for you" checklist
   right below. Enter → Ready.
3. **Ready — "You're set".** `✓ already set up` where so; the key grid
   and the detach line; then the send/inbox drawing, the examples and the
   guide link. Enter ends (`last_enter`). The ctrl+j "try it" is gone.

Enter on Choose with nothing to run goes straight to Ready.

**Left to the builder:** exact spacing, the harness line's form, how
details wrap at narrow widths, test names.
