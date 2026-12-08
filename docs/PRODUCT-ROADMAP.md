# Relay roadmap

Goal: **`claude agents` for every harness, plus shells, plus messaging between agents.** One list
of every agent session in the terminal you already use; attach full-screen, `ctrl+\` back. No
daemon: `rl`, `rl-session` holders and plain files. What is done is in git.

## Next

* Antigravity hooks — its `hooks.json` events differ from Gemini's and have no permission event,
  so its rows can't say "needs input" (today its state is a guess from the screen: `working?`).
* Reply from the peek pane without attaching (peek itself shipped in #237).

## Later

* `option+enter` as a new line under tmux (pending a capture of the bytes it sends).
* Antigravity in its own background (`agy remote-control`, untested for local sessions).
* `rl mcp` inside Codex knowing its caller (Codex runs MCP servers without the session's env).
* Lister timeouts that leave no threads lingering.
* `rl setup --harness X` through the wizard, not only plain output.
* Compatibility CI: recorded fixtures of the real CLIs, and a nightly run against them.
* Verify live what's left: an `agy` session calling `who`, `/stop` on a Codex turn open elsewhere,
  Relay starting the Codex daemon, `claude rm`.

## Dropped

* Flows, schedules and reactions; the report arc, briefer, catch-up and summaries; the co-worker
  layer, notifications, the pane redesign and the project overview (2026-11-07 slim pivot).
* The daemon, ledger and protocol crates (`rld`, `rl-daemon`, `rl-proto`, `rl-ledger`, `rl-flow`,
  `rl-cli`).
* Archiving Codex threads (`ctrl+x` removes instead).

## Done lately

The intent-level `Harness` trait (stable contracts only, no screen reading to act); `/project`;
peek (`space`); `ctrl+\` detaching under CSI u terminals; the first frame inside the settle;
socket paths kept under macOS's 104 bytes (`rl-core`, hashed when long). The markdown reader
(2026-12-07, #247, #249, #250, #251): `ctrl+p` and `ctrl+]` open what a session wrote full-screen, notes by block
or phrase go back to the session as mail, and every markdown file a session wrote is one to read
until opened, unless `reader.ignore` says not or it lies outside the session's project; a cheap git sweep sees writes in a session's own
worktree, and `ctrl+p` lists what its branch committed first (`▤ on branch`). `rl rm` waits out a
closing holder's last write (#252). Markdown falls in groups you name (`reader.groups`, tabs in the picker, `quiet`)
(#253); `~/.relay/config.md` and `config.schema.json` guide an agent through Relay's settings, and
`/config <request>` asks the selected one to make a change (#254). `ctrl+p` opens at once: own checkout first, other worktrees
from the sweep's cache or asked in parallel, the last list shown while it refreshes (#255). Mail reaches an idle session at once: Claude by an
`asyncRewake` waiter (checked live 2026-12-08), Codex by `codex queue`, an idle Gemini or Antigravity
Relay holds by a guarded typed nudge, else at its next turn (#256). Git has the rest.
