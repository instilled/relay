//! `config.md`, the guide `rl` writes beside `config.json` with
//! `config.schema.json` (`schema::ensure`): how an agent changes Relay's
//! config for you; `/config` points it here. Its key reference is
//! `schema::reference`, made from the same table as the schema. Relay puts
//! nothing in a harness's own folders for this.

use anyhow::{Context as _, Result};
use rl_core::Home;
use std::path::PathBuf;

/// The guide's file name, beside `config.json`.
pub const FILE: &str = "config.md";

/// Where the guide is.
pub fn path(home: &Home) -> PathBuf {
    home.path().join(FILE)
}

/// What the guide says before its key reference.
const BODY: &str = r#"# Relay config

Relay (`rl`) keeps its settings in `$RELAY_HOME/config.json` (default `~/.relay/config.json`). Beside it, `rl` writes `config.schema.json`, the JSON Schema of every key, and this guide (`config.md`). Edit the file directly: there is no command or tool for it.

## Rules

- **Strict.** A key Relay does not know is an error and `rl` will not start. Use only the keys below. `"$schema": "./config.schema.json"` at the top is allowed (editors then check the file); add it if the file has none.
- **Keep what is there.** Change only what was asked; leave other keys, and what the list keeps for itself (`list.order`, `list.hidden`, `list.pins`, `setup.declined`), as they are. A key left out takes its default.
- **Regexes** (`reader.ignore`, `reader.groups[].match`) are Rust `regex` syntax, matched against a file's path from its git checkout's root, such as `docs/plans/x.md` (no leading `/`). In JSON a backslash is doubled: `"(^|/)PLAN\\.md$"`. A regex that does not compile is skipped, and `rl doctor` names it.
- **`reader.ignore`**: a list you give replaces the default (`^\.[^/]+/`, `(^|/)CHANGELOG\.md$`), so repeat the defaults you still want.
- **`reader.groups`**: in order; a file falls in the first group with a matching regex, else in the implicit `rest`. Names are unique, not empty, not `all`. An entry named `rest` takes `quiet` only, never `match`. `quiet: true` lists a group's files without asking you to read them.
- **Keys**: `keys.detach` and `keys.read` are ctrl keys and must differ; `keys.back` is any key.
- **Colours** (`list.colors`): red, blue, green, yellow, purple, orange, pink, cyan, or `#rrggbb`.

## Recipes

Plans in their own tab, docs quiet, the rest as before:

```json
{
  "$schema": "./config.schema.json",
  "reader": {
    "groups": [
      { "name": "plans", "match": ["^docs/(superpowers|plans)/", "(^|/)PLAN\\.md$"] },
      { "name": "docs", "match": ["^docs/"], "quiet": true }
    ]
  }
}
```

Never ask to read drafts, keeping the defaults:

```json
{ "reader": { "ignore": ["^\\.[^/]+/", "(^|/)CHANGELOG\\.md$", "^drafts/"] } }
```

Other keys to leave a session, group by state, a typed line a Claude prompt:

```json
{ "keys": { "detach": "ctrl+g" }, "list": { "grouping": "state", "default": "claude" } }
```

## Check it

1. The file is valid JSON and matches `config.schema.json` (unknown keys, types, enums, required `name`/`group`/`key`/`at`). Use a JSON Schema validator if one is at hand; otherwise check each key against the reference below.
2. Run `rl doctor`: it names a config that does not load, and each regex that does not compile.
3. Tell the user to restart `rl` (quit the list and start it again) to pick the change up.

## Keys

"#;

/// The guide as written.
pub fn text() -> String {
    format!("{BODY}{}", crate::schema::reference())
}

/// Writes the guide beside `config.json` where it is missing or not this
/// `rl`'s. Whether it wrote.
pub fn ensure(home: &Home) -> Result<bool> {
    let p = path(home);
    let want = text();
    if std::fs::read(&p).is_ok_and(|b| b == want.as_bytes()) {
        return Ok(false);
    }
    std::fs::create_dir_all(home.path())?;
    rl_core::atomic::write(&p, want.as_bytes()).with_context(|| p.display().to_string())?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ensure_writes_it_once_and_again_when_stale() {
        let tmp = tempfile::tempdir().unwrap();
        let home = Home::at(tmp.path().join("relay"));
        assert!(ensure(&home).unwrap(), "missing: written");
        assert!(!ensure(&home).unwrap(), "the same: left");
        std::fs::write(path(&home), "old").unwrap();
        assert!(ensure(&home).unwrap(), "stale: written");
        assert_eq!(std::fs::read_to_string(path(&home)).unwrap(), text());
    }

    #[test]
    fn it_has_rules_recipes_and_every_key() {
        let t = text();
        assert!(t.starts_with("# Relay config\n\n"), "no frontmatter: {t}");
        assert!(t.contains("config.schema.json") && t.contains("rl doctor") && t.contains("restart"));
        for k in crate::schema::paths() {
            let last = k.rsplit('.').next().unwrap();
            assert!(t.contains(&format!("`{last}`")), "{k}");
        }
        // The recipes are configs.
        let tmp = tempfile::tempdir().unwrap();
        let home = rl_core::Home::at(tmp.path().join("relay"));
        std::fs::create_dir_all(home.path()).unwrap();
        let mut n = 0;
        for block in t.split("```json\n").skip(1) {
            let json = block.split("```").next().unwrap();
            std::fs::write(home.config_json(), json).unwrap();
            crate::config::Config::load(&home).unwrap_or_else(|e| panic!("{json}: {e:#}"));
            n += 1;
        }
        assert_eq!(n, 3);
    }
}
