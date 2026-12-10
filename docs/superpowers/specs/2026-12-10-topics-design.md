# Topics: a third view, by what the work is about

## Why

More and more sessions stay open: some active, others parked as a stack of tasks for later. The
list groups them by project or by state; neither says which sessions belong to the same piece of
work when that work spans projects (billing touches `api` and `web`). A topic names that work, and a
view grouped by topic shows each stack together.

## What

- **One topic per session**, any name, across projects. A session has at most one. (The user's
  call: several topics per session would mean a session showing twice in the view.)
- **A third view.** `ctrl+s` (and `/group`) cycles project → state → topic. In the topic view:
  ```
  relay · 8 sessions · 2 need you · by topic

  billing · 3                                     (header in the topic's colour)
   ● migrate invoices   codex   needs input   api  · 9m
   ● stripe webhooks    claude  working       api  · 1m
  auth · 2
   ● fix the login      claude  needs input   web  · 2m
  no topic · 2                                    (dim, always last)
   ● flaky e2e          claude  working       web  · 1m
  ```
  Each row shows its project (its name as the project view's header would) before its age. Topic headers carry the topic's colour. Sessions with no topic sit last
  under a dim `no topic` header (the user's call).
- **A badge in the other views** (the user's call). In the project and state views a session's
  topic stands as a badge where its PR's `#N` stands, before it, in the topic's colour, no
  brackets. The badges stand in aligned columns: the topic column as wide as the widest topic
  among the rows shown (capped), the `#N` column after it, then the age; a row with no topic or no
  PR leaves its column blank.
  ```
  api  main
   ● migrate invoices   codex   needs input   moves rows…   billing  #42  9m
   ● sso spike          agy     idle          spike done    auth          3d
   ● flaky e2e          claude  working       retries…               #57  1m
  ```
  Narrow rows cut the summary first; past that the topic badge goes before the `#N`. Not in the
  topic view, whose headers say it.
- **Filing.**
  - `/topic <name>` on a session's row files it; `tab` completes the topics there are; `/topic`
    alone takes it out of its topic.
  - `topic:<name>` anywhere on the command line, when it starts something, files what it starts:
    the word is taken out before the line is read, so `topic:billing agy do this` and
    `agy do this topic:billing` both start agy with the prompt "do this", in billing. While it is
    typed the line's right end says so: `agent · agy · in billing`. Any `topic:` word counts (the
    user's call, option 1: one predictable rule; the label shows it before `enter`). Not read in a
    peek reply (its words go to the session as they are) nor in a `/` command.
  - In the topic view, typing on a topic's header or one of its rows starts the new session in
    that topic, and the line says `· in <topic>`; a `topic:` word on the line wins over it.
- **Colours.** A topic gets a colour from the `/colour` palette the first time it is used, and
  keeps it.
- **Order.** Topics stand in the order they were first used; they can be reordered as projects can
  (`shift+↑↓` on a header). `no topic` is always last.
- **Lifetime.** A topic with no session left in it is gone: off the list, its colour and place
  forgotten. A finished stack clears itself.
- **Search.** `topic:billing` in `ctrl+f` narrows to that topic, as `in:`/`is:` do, in every
  view; `tab` completes it there too (the user's call).

## Approaches

1. **Chosen: a per-session setting, as names, pins and colours are.** `ListPrefs` gets `topics`
   (row key → topic name) and a small list of topics in use with their order and colour. The view
   is a third `Grouping` beside `Project` and `State` in `rows/build.rs`. `ListPrefs::carry`
   carries a session's topic to its new key when a Claude is woken as a new session, as it does its
   name and colour. Nothing outside the sessions holds a topic, so an empty one is simply gone.
2. Topics as things of their own (`[{name, colour, sessions}]`): order and colour in one place,
   but carrying, removing and hiding become list edits instead of what rows already do, and empty
   topics need cleaning up.
3. The topic in the session's name (`billing: …`): no storage, but it clutters names, and Claude
   applies a new name only at its next start. Dropped.

## Settled by the designer (not the user's calls; check them)

- **The view is built like the state view** (`by_state`), not the project view: hidden rows
  follow `ctrl+o` as everywhere; what the state view folds away (buried) is folded the same way,
  counted under its topic's header. Pinned rows stand first in their topic.
- **Rows within a topic** stand as the state view orders them (needs you first, then the rest
  by age). `shift+↑↓` on a row in this view moves nothing and says
  `rows move in the project view`; on a topic header it moves the topic.
- **Names.** A topic name is one word (letters, digits, `-`, `_`, `.`), matched without regard to
  case and kept as first spelled. `topic:` with no name, or a name with other characters, is left
  as text on the line. `/topic a b` says names are one word.
- **What `topic:` applies to.** Anything the line starts: an agent or a shell.
- **Typing in the topic view** on `no topic`'s header or rows, or with nothing under the cursor,
  starts with no topic.
- **Writing a new session's topic.** Under its key when its start reports it (`Done.select`, or
  `back`); a start that fails or reports no key files nothing, and the footer's word on the start
  is all there is.
- **Lifetime.** A topic lives while some row key in `topics` names it, hidden rows and rows not
  listed right now included, so a harness slow to list at startup costs no colour. `ctrl+x` remove
  drops the removed row's topic. A topic with no listed row shows no header.
- **`/group`** cycles as `ctrl+s` does; `/group topic` (with `project`, `state`) goes straight to
  one. The view is kept in `config.json` and through `/restart`, as the other two are. The hints
  name the next view.
- **Colours.** The next palette colour in rotation, wrapping once all are used. `/colour` on a
  topic header changes the topic's colour. Rows keep their own colours; the topic's is its
  header's only.
- **The project on a row**, shells included: the project's name as its header in the project view
  would show it, dim, before the age; cut first when the row is narrow.
- **A search** in force narrows the topic view as it does the others; a topic with no row left
  shows no header.

## Non-goals

- Several topics per session; topic tabs that filter the list (a `topic:` search covers it).
- Topics for projects (headers) — only sessions have one.

## Constraints

- `config.json` stays the one store, validated by `config.schema.json`; `config.md` documents
  the new fields. No backward compatibility shims are needed for older configs beyond serde
  defaults (empty).
- A new session's key is known when its start reports it (`Done.select`, or `back` for one started
  in the terminal), possibly before it is listed: its topic is written under that key then.
- Shells may have a topic too (they are sessions on the list).

## Left to the builder

The exact config field names; how the project shows on a row in the topic view (a column or a
dim suffix, fitting the row's width rules); where topic order lives (`Order` under a topics key or
a list of its own); tests in `rows/tests.rs` for the view and in `tui/tests.rs` for `/topic`,
`topic:` on the line, the label, starting in a topic, carrying and an emptied topic; README (views,
keys, commands), `config.md`, `config.schema.json`.
