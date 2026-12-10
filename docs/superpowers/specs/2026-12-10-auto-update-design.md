# Auto-update

## Why

Users don't get new features: updating means remembering to run the `install.sh` line again. Most
never do.

## Approaches

- **A. Tell them, they update.** A daily check, a footer notice and `/update`. Nothing changes
  without a yes, but people who ignore footers stay behind, which is the problem.
- **B. Update automatically, asked once (picked).** `rl setup` asks "Keep Relay up to date
  automatically?" (default yes). When on, the daily check also installs, and the footer says what
  arrived. Answering no gives A.
- **C. `rl update` only.** Nobody learns a release exists. Rejected.

## Goals

- A release install stays current without the user doing anything, once they've said yes.
- They see what arrived: the release notes (PR titles) open in Relay's reader.
- Anyone who said no still hears that a release exists, and `/update` installs it.

## Non-goals

- Builds from a checkout (`RELEASE == "dev"`) never check and never update themselves.
- No background daemon: the check runs only while the list runs.

## Anti-goals

- No surprise network traffic: the README says what goes out and how to stop it.
- Never break a running session: install by `install.sh`'s copy-beside-then-rename. `rebuilt`
  already carries `rl mcp` over, and the list offers `/restart`.

## Design

- **Config:** `setup.update`: `"auto" | "notify" | "off"`. Unset (older installs that never
  reran setup) behaves as `notify`, so they hear about releases.
- **Wizard:** a step after Annotate, "Updates": yes keeps Relay up to date automatically
  (`auto`), no means notify only (`notify`).
- **Check:** at most once every 24h while the list runs, off the UI thread.
  `curl -fsSL --max-time 10 https://api.github.com/repos/<repo>/releases/latest` returns
  `tag_name` and `body`. If curl is missing or the call fails, nothing happens (logged at debug).
  The result is kept in `$RELAY_HOME/update/state.json`.
- **Newer:** a tag different from ours (`RL_VERSION`) whose day (`YYYY.MM-DD`) is not before
  ours, so the check never downgrades.
- **Install:** download the release's own `install.sh` (`…/releases/download/<tag>/install.sh`)
  and run it as `sh install.sh --version <tag> --bin-dir <dir of this rl>`. Skipped (notify
  instead) where this `rl` is a symlink or its folder is not writable.
- **Footer:**
  - With `auto`, after installing: `updated to <tag> · /whatsnew · /restart`.
  - With `notify`: `relay <tag> is out · /update`.
- **`/update`:** installs now. **`/whatsnew`:** opens the notes (`update/whats-new.md`) in the
  reader. **`rl update`:** check and install now, in any mode but dev. **`rl update --check`:**
  says only.
- **Docs:** README's "Nothing leaves your machine" line names the daily check and `update: off`,
  plus an Update section. Config schema and docs get `setup.update`.

## Left to the builder

Wording, state-file shape, test seams (`RELAY_RELEASE_URL` and a release-API override for
tests, as `install.sh` already has).
