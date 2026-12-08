//! The `relay-config` skill `rl setup` puts where a harness loads skills
//! (a profile's `skills`): how an agent changes Relay's `config.json` for
//! you. Its key reference is `schema::reference`, made from the same table
//! as `config.schema.json`.

use rl_detect::setup::SKILL;

/// What the skill says before its key reference.
const BODY: &str = r#"# Relay config

Relay (`rl`) keeps its settings in `$RELAY_HOME/config.json` (default `~/.relay/config.json`). Beside it, `rl` writes `config.schema.json`, the JSON Schema of every key. Edit the file directly: there is no command or tool for it.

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

/// The skill's `SKILL.md`.
pub fn text() -> String {
    format!(
        "---\nname: {SKILL}\ndescription: Configure Relay (the rl agent list) by editing its config.json. Use when asked to change Relay settings: reader groups or tabs, which markdown to ignore or read, plans, keys (detach, read, back), list options (grouping, shown rows, default harness, projects), colours, names, badges or harnesses.\n---\n\n{BODY}{}",
        crate::schema::reference()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_has_frontmatter_rules_recipes_and_every_key() {
        let t = text();
        assert!(
            t.starts_with("---\nname: relay-config\ndescription: Configure Relay"),
            "{t}"
        );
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
