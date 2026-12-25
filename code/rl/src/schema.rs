//! Every key `config.json` takes, described once (`TOP`): the JSON Schema
//! `rl` writes beside it (`config.schema.json`, `json`) and the key
//! reference in the guide beside it (`config.md`, `config_guide`) are both made from
//! it, and a test fails where a field of `config::File` is missing here.

use anyhow::{Context as _, Result};
use rl_core::Home;
use serde_json::{Map, Value, json};
use std::path::PathBuf;

/// What a key holds.
#[derive(Debug, Clone, Copy)]
pub enum Ty {
    Str,
    Bool,
    /// A list of strings.
    Strs,
    /// An object of strings, by any name.
    StrMap,
    /// An RFC 3339 time: `2026-11-07T10:00:00Z`.
    Time,
    /// One of these words.
    Enum(&'static [&'static str]),
    /// An object of these keys, no other.
    Obj(&'static [Key]),
    /// A list of such objects.
    Objs(&'static [Key]),
}

/// One key: its name, what it holds, whether it must be there (in its
/// object), its default (JSON, or words where it is found, not fixed), what
/// it does, and an example value (JSON; empty for an object, whose keys'
/// examples make it).
#[derive(Debug, Clone, Copy)]
pub struct Key {
    pub name: &'static str,
    pub ty: Ty,
    pub required: bool,
    pub default: &'static str,
    pub about: &'static str,
    pub example: &'static str,
}

const fn key(name: &'static str, ty: Ty, default: &'static str, about: &'static str, example: &'static str) -> Key {
    Key {
        name,
        ty,
        required: false,
        default,
        about,
        example,
    }
}

const fn must(name: &'static str, ty: Ty, about: &'static str, example: &'static str) -> Key {
    Key {
        name,
        ty,
        required: true,
        default: "",
        about,
        example,
    }
}

const ORDER: &[Key] = &[
    must(
        "group",
        Ty::Str,
        "A project's header key, `g:<folder>`; or `projects` for the order of the projects themselves.",
        r#""g:/home/me/code/shop""#,
    ),
    key(
        "rows",
        Ty::Strs,
        "[]",
        "Row keys, first on top; under `projects`, header keys.",
        r#"["n:claude:ab12cd34"]"#,
    ),
];

const HIDDEN: &[Key] = &[
    must(
        "key",
        Ty::Str,
        "A row's key, or a project's `g:<folder>`.",
        r#""g:/home/me/code/old""#,
    ),
    must("at", Ty::Time, "When it was hidden.", r#""2026-11-07T10:00:00Z""#),
];

const TOPIC: &[Key] = &[
    must("name", Ty::Str, "The topic's name: one word.", r#""billing""#),
    must("color", Ty::Str, "Its colour, a palette name or #rrggbb.", r#""blue""#),
];

const LIST: &[Key] = &[
    key(
        "grouping",
        Ty::Enum(&["project", "state", "topic"]),
        r#""project""#,
        "Rows under their project folders, or under Needs input · Working · Done, or under their topics (`ctrl+s`, `/group`).",
        r#""state""#,
    ),
    key(
        "show_agents",
        Ty::Bool,
        "true",
        "Agent sessions shown (`/agents`).",
        "true",
    ),
    key(
        "show_shells",
        Ty::Bool,
        "true",
        "Shell sessions shown (`/shells`).",
        "true",
    ),
    key(
        "show_hidden",
        Ty::Bool,
        "false",
        "What you hid shown, dimmed (`/hidden`).",
        "false",
    ),
    key(
        "order",
        Ty::Objs(ORDER),
        "[]",
        "Rows in the order you moved them, per project; and the projects' (kept by the list).",
        "",
    ),
    key(
        "hidden",
        Ty::Objs(HIDDEN),
        "[]",
        "What you hid (`/hide`), and when (kept by the list).",
        "",
    ),
    key(
        "pins",
        Ty::Strs,
        "[]",
        "Row keys, in the order pinned (`/pin`).",
        r#"["n:claude:ab12cd34"]"#,
    ),
    key(
        "names",
        Ty::StrMap,
        "{}",
        "Your names for rows (by row key) and projects (`g:<folder>`) (`/rename`).",
        r#"{"g:/home/me/code/shop": "shop"}"#,
    ),
    key(
        "colors",
        Ty::StrMap,
        "{}",
        "Your colours for rows, by row key: red, blue, green, yellow, purple, orange, pink, cyan, or `#rrggbb` (`/colour`). A harness's own colour wins.",
        r##"{"n:claude:ab12cd34": "#ff8800"}"##,
    ),
    key(
        "topic_of",
        Ty::StrMap,
        "{}",
        "The topic each row is filed under, by row key.",
        r#"{"n:claude:ab12cd34": "billing"}"#,
    ),
    key(
        "topics",
        Ty::Objs(TOPIC),
        "[]",
        "The topics in use, in the order named, each with its colour (kept by the list).",
        "",
    ),
    key(
        "default",
        Ty::Str,
        r#""shell""#,
        "What a typed line starts when its first word names no harness: `shell`, or an agent harness by profile name (`claude`), the line its prompt (`/default`).",
        r#""claude""#,
    ),
    key(
        "projects",
        Ty::Strs,
        "[]",
        "Folders shown as projects even with nothing in them, in the order added (`/project`).",
        r#"["/home/me/code/docs"]"#,
    ),
];

const SETUP: &[Key] = &[
    key(
        "declined",
        Ty::Strs,
        "[]",
        "Setup changes you unticked, never made until removed from here: `<harness>/hooks`, `<harness>/mcp`, `<harness>/annotate`.",
        r#"["codex/mcp"]"#,
    ),
    key(
        "annotate",
        Ty::Bool,
        "false",
        "ctrl+g in a Claude, Codex or agy session opens its last reply in Relay's reader (`rl edit`). Set by the `ctrl+g annotate` row on `rl setup`'s first screen; `rl setup --remove` turns it off.",
        "true",
    ),
    key(
        "editor_was",
        Ty::Str,
        "null",
        "The `env.VISUAL` Claude's settings had before Relay's: the editor for files that are not a prompt, put back by `rl setup --remove`. Kept by `rl setup`.",
        r#""hx""#,
    ),
    key(
        "editor_found",
        Ty::Str,
        "null",
        "Your shell's `$VISUAL` (else `$EDITOR`) as `rl setup` found it, where Claude's settings had no editor of yours: what `rl edit` opens a file that is not a prompt in, inside Claude. Never put back into Claude's settings; `rl setup --remove` clears it. Kept by `rl setup`.",
        r#""code -w""#,
    ),
    key(
        "update",
        Ty::Enum(&["auto", "notify", "off"]),
        "null",
        "How a release install keeps up with new releases. `auto`: once a day, while the list runs, Relay asks GitHub for the latest release and installs it (`/whatsnew` says what arrived). `notify`: it asks, and the footer says a release is out (`/update` installs it). `off`: GitHub is never asked. Unset: as `notify`. Set by the `Update automatically` row on `rl setup`'s first screen. A build from a checkout never updates itself.",
        r#""auto""#,
    ),
];

const KEYS: &[Key] = &[
    key(
        "detach",
        Ty::Str,
        r#""ctrl+\\""#,
        "Leaves an attached session for the list: `ctrl+` and a letter (not c, h, i, j, m), one of `\\ ] [ ^ _`, or a digit 2-7. Not the same byte as `read`.",
        r#""ctrl+g""#,
    ),
    key(
        "read",
        Ty::Str,
        r#""ctrl+]""#,
        "Opens the reader from an attached session: a ctrl key, as `detach`.",
        r#""ctrl+_""#,
    ),
    key(
        "back",
        Ty::Str,
        r#""esc""#,
        "Steps back out of the reader and the picker: any key, `[ctrl+|alt+|shift+]<key>` (`q`, `esc`, `alt+left`).",
        r#""q""#,
    ),
];

const GROUP: &[Key] = &[
    must(
        "name",
        Ty::Str,
        "Its tab's name: unique, not empty, not `all`. `rest` is the group of what no other matches: it takes `quiet` only.",
        r#""plans""#,
    ),
    key(
        "match",
        Ty::Strs,
        "[]",
        "Regexes over a file's path from its checkout's root (`docs/plan.md`); any one matching puts it here.",
        r#"["^docs/superpowers/", "(^|/)PLAN\\.md$"]"#,
    ),
    key(
        "quiet",
        Ty::Bool,
        "false",
        "Its files are listed and marked but never want you (no count, no `read me`).",
        "false",
    ),
];

const READER: &[Key] = &[
    key(
        "ignore",
        Ty::Strs,
        r#"["^\\.[^/]+/", "(^|/)CHANGELOG\\.md$"]"#,
        "Regexes over a markdown file's path from its checkout's root: a match is never one to read. A list given replaces the default; `[]` ignores nothing.",
        r#"["^\\.[^/]+/", "(^|/)CHANGELOG\\.md$", "^drafts/"]"#,
    ),
    key(
        "groups",
        Ty::Objs(GROUP),
        "[]",
        "Groups the files to read fall in, in order, as tabs in the picker: a file is the first group's whose regex matches, else `rest`'s. None: one list, no tabs.",
        "",
    ),
];

/// The top of `config.json`.
pub const TOP: &[Key] = &[
    key(
        "harnesses",
        Ty::Strs,
        "every agent harness on PATH",
        "What `new` offers, by profile name (`claude`, `codex`, `antigravity`, `cursor`, `opencode`). Left out: whatever is found, so one installed later is offered too.",
        r#"["claude", "codex"]"#,
    ),
    key(
        "badges",
        Ty::Strs,
        r#"["gh-pr"]"#,
        "What stands beside a branch. `gh-pr`: its open pull request and build, on project headers and on sessions in a worktree of their own, by `gh`. Any other is a command of yours a project header runs in its folder, `RELAY_BRANCH` set (`$RELAY_HOME/plugins/` is on its `PATH`), and shows the first line of. `[]` for none.",
        r#"["gh-pr"]"#,
    ),
    key("setup", Ty::Obj(SETUP), "{}", "What you told setup.", ""),
    key(
        "list",
        Ty::Obj(LIST),
        "{}",
        "The list: grouping, toggles, and what you moved, hid, pinned, renamed, coloured and added.",
        "",
    ),
    key(
        "keys",
        Ty::Obj(KEYS),
        "{}",
        "Keys you can set. Must differ: `detach` and `read`.",
        "",
    ),
    key(
        "reader",
        Ty::Obj(READER),
        "{}",
        "The markdown reader: what is never to read, and the groups the rest fall in.",
        "",
    ),
];

/// The schema's file name, beside `config.json`; what `$schema` names.
pub const FILE: &str = "config.schema.json";

/// Where the schema is.
pub fn path(home: &Home) -> PathBuf {
    home.path().join(FILE)
}

/// The JSON Schema of `config.json`: every key in `TOP`, nothing else
/// (`additionalProperties: false`, as the config is strict), but `$schema`
/// at the top.
pub fn json() -> Value {
    let mut top = object(TOP);
    top["properties"]["$schema"] = json!({
        "type": "string",
        "description": "This schema, for an editor: \"./config.schema.json\"."
    });
    let mut out = json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "title": "Relay config.json",
        "description": "Relay's config ($RELAY_HOME/config.json, default ~/.relay/config.json). Strict: a key not here is an error. Written by rl; edit by hand, then restart rl.",
    });
    for (k, v) in top.as_object().expect("an object").clone() {
        out[k] = v;
    }
    out
}

fn object(keys: &[Key]) -> Value {
    let mut props = Map::new();
    for k in keys {
        props.insert(k.name.into(), one(k));
    }
    let required: Vec<&str> = keys.iter().filter(|k| k.required).map(|k| k.name).collect();
    let mut o = json!({ "type": "object", "properties": props, "additionalProperties": false });
    if !required.is_empty() {
        o["required"] = json!(required);
    }
    o
}

fn ty(t: Ty) -> Value {
    match t {
        Ty::Str => json!({ "type": "string" }),
        Ty::Bool => json!({ "type": "boolean" }),
        Ty::Strs => json!({ "type": "array", "items": { "type": "string" } }),
        Ty::StrMap => json!({ "type": "object", "additionalProperties": { "type": "string" } }),
        Ty::Time => json!({ "type": "string", "format": "date-time" }),
        Ty::Enum(words) => json!({ "type": "string", "enum": words }),
        Ty::Obj(keys) => object(keys),
        Ty::Objs(keys) => json!({ "type": "array", "items": object(keys) }),
    }
}

fn one(k: &Key) -> Value {
    let mut v = ty(k.ty);
    v["description"] = json!(k.about);
    if let Ok(d) = serde_json::from_str::<Value>(k.default) {
        v["default"] = d;
    }
    if let Some(e) = example_of(k) {
        v["examples"] = json!([e]);
    }
    v
}

/// A key's example: its own, or, for an object, its keys'; for a list of
/// objects, one made of its keys'.
fn example_of(k: &Key) -> Option<Value> {
    if !k.example.is_empty() {
        return Some(serde_json::from_str(k.example).unwrap_or_else(|e| panic!("{}'s example: {e}", k.name)));
    }
    match k.ty {
        Ty::Obj(keys) => Some(example(keys)),
        Ty::Objs(keys) => Some(json!([example(keys)])),
        _ => None,
    }
}

/// An object with every one of `keys` set to its example.
fn example(keys: &[Key]) -> Value {
    let mut o = Map::new();
    for k in keys {
        if let Some(v) = example_of(k) {
            o.insert(k.name.into(), v);
        }
    }
    Value::Object(o)
}

/// A whole `config.json` with every key set to its example.
pub fn full_example() -> Value {
    example(TOP)
}

/// The schema as written: pretty, a new line at its end.
pub fn text() -> String {
    let mut s = serde_json::to_string_pretty(&json()).expect("a schema");
    s.push('\n');
    s
}

/// Writes the schema and the guide (`config_guide`) beside `config.json`,
/// each where it is missing or not this `rl`'s. Whether it wrote either.
pub fn ensure(home: &Home) -> Result<bool> {
    let p = path(home);
    let want = text();
    let mut wrote = false;
    if !std::fs::read(&p).is_ok_and(|b| b == want.as_bytes()) {
        std::fs::create_dir_all(home.path())?;
        rl_core::atomic::write(&p, want.as_bytes()).with_context(|| p.display().to_string())?;
        wrote = true;
    }
    Ok(crate::config_guide::ensure(home)? || wrote)
}

/// The key reference, as markdown: a table per object, every key with its
/// type, default, what it does and an example.
pub fn reference() -> String {
    let mut out = String::new();
    section(&mut out, "", TOP);
    out
}

fn section(out: &mut String, at: &str, keys: &[Key]) {
    let title = if at.is_empty() {
        "top level".to_string()
    } else {
        format!("`{at}`")
    };
    out.push_str(&format!(
        "### {title}\n\n| key | type | default | what |\n| --- | --- | --- | --- |\n"
    ));
    for k in keys {
        let default = match (k.required, k.default) {
            (true, _) => "required".to_string(),
            (_, d) if serde_json::from_str::<Value>(d).is_ok() => format!("`{d}`"),
            (_, d) => d.to_string(),
        };
        let eg = match k.ty {
            Ty::Obj(_) | Ty::Objs(_) => String::new(),
            _ => format!(" e.g. `{}`", k.example),
        };
        out.push_str(&format!(
            "| `{}` | {} | {} | {}{} |\n",
            k.name,
            words(k.ty),
            default.replace('|', "\\|"),
            k.about.replace('|', "\\|"),
            eg.replace('|', "\\|")
        ));
    }
    out.push('\n');
    for k in keys {
        let path = if at.is_empty() {
            k.name.to_string()
        } else {
            format!("{at}.{}", k.name)
        };
        match k.ty {
            Ty::Obj(sub) => section(out, &path, sub),
            Ty::Objs(sub) => section(out, &format!("{path}[]"), sub),
            _ => {}
        }
    }
}

fn words(t: Ty) -> String {
    match t {
        Ty::Str => "string".into(),
        Ty::Bool => "bool".into(),
        Ty::Strs => "[string]".into(),
        Ty::StrMap => "{name: string}".into(),
        Ty::Time => "time (RFC 3339)".into(),
        Ty::Enum(w) => w.join(" \\| "),
        Ty::Obj(_) => "object".into(),
        Ty::Objs(_) => "[object]".into(),
    }
}

/// Every key's path: `list.order[].group`.
pub fn paths() -> Vec<String> {
    fn walk(at: &str, keys: &[Key], out: &mut Vec<String>) {
        for k in keys {
            let p = if at.is_empty() {
                k.name.to_string()
            } else {
                format!("{at}.{}", k.name)
            };
            out.push(p.clone());
            match k.ty {
                Ty::Obj(sub) => walk(&p, sub, out),
                Ty::Objs(sub) => walk(&format!("{p}[]"), sub, out),
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    walk("", TOP, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The key paths in a JSON value: objects by key (not into a map of
    /// names), lists as `[]`.
    fn paths_in(v: &Value, at: &str, maps: &[String], out: &mut Vec<String>) {
        match v {
            Value::Object(o) if !maps.iter().any(|m| m == at) => {
                for (k, v) in o {
                    let p = if at.is_empty() { k.clone() } else { format!("{at}.{k}") };
                    out.push(p.clone());
                    paths_in(v, &p, maps, out);
                }
            }
            Value::Array(a) => {
                for v in a {
                    paths_in(v, &format!("{at}[]"), maps, out);
                }
            }
            _ => {}
        }
    }

    fn maps() -> Vec<String> {
        vec!["list.names".into(), "list.colors".into(), "list.topic_of".into()]
    }

    /// A tiny JSON Schema check, for the keywords `json` uses.
    fn valid(schema: &Value, v: &Value) -> Result<(), String> {
        if let Some(e) = schema.get("enum").and_then(Value::as_array)
            && !e.contains(v)
        {
            return Err(format!("{v} not one of {e:?}"));
        }
        match schema.get("type").and_then(Value::as_str) {
            Some("string") if !v.is_string() => return Err(format!("{v} is no string")),
            Some("boolean") if !v.is_boolean() => return Err(format!("{v} is no bool")),
            Some("array") => {
                let a = v.as_array().ok_or(format!("{v} is no list"))?;
                for i in a {
                    valid(&schema["items"], i)?;
                }
            }
            Some("object") => {
                let o = v.as_object().ok_or(format!("{v} is no object"))?;
                let props = schema.get("properties").and_then(Value::as_object);
                for r in schema.get("required").and_then(Value::as_array).into_iter().flatten() {
                    if !o.contains_key(r.as_str().unwrap()) {
                        return Err(format!("{r} missing"));
                    }
                }
                for (k, x) in o {
                    match (props.and_then(|p| p.get(k)), &schema["additionalProperties"]) {
                        (Some(s), _) => valid(s, x)?,
                        (None, Value::Bool(false)) => return Err(format!("unknown key {k}")),
                        (None, Value::Object(_)) => valid(&schema["additionalProperties"], x)?,
                        (None, _) => {}
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }

    #[test]
    fn every_field_of_the_config_is_described_and_nothing_else() {
        let mut want: Vec<String> = Vec::new();
        paths_in(&crate::config::full_file(), "", &maps(), &mut want);
        want.sort();
        want.dedup();
        let mut have = paths();
        have.sort();
        assert_eq!(have, want, "schema::TOP and config::File differ");
    }

    #[test]
    fn the_full_example_loads_and_validates_and_has_every_key() {
        let ex = full_example();
        let mut got = Vec::new();
        paths_in(&ex, "", &maps(), &mut got);
        got.sort();
        got.dedup();
        let mut all = paths();
        all.sort();
        assert_eq!(got, all, "every key in the example");
        valid(&json(), &ex).unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let home = Home::at(tmp.path().join("relay"));
        std::fs::create_dir_all(home.path()).unwrap();
        let mut with = ex.clone();
        with["$schema"] = json!("./config.schema.json");
        std::fs::write(home.config_json(), with.to_string()).unwrap();
        crate::config::Config::load(&home).expect("the example is a config");
    }

    #[test]
    fn the_schema_refuses_what_the_config_refuses() {
        let s = json();
        valid(&s, &json!({"$schema": "./config.schema.json"})).unwrap();
        for bad in [
            json!({"bogus": 1}),
            json!({"list": {"bogus": true}}),
            json!({"list": {"grouping": "folder"}}),
            json!({"reader": {"groups": [{"match": ["x"]}]}}),
            json!({"reader": {"groups": [{"name": "a", "matches": ["x"]}]}}),
            json!({"keys": {"read": 1}}),
            json!({"list": {"hidden": [{"key": "g:/w"}]}}),
        ] {
            assert!(valid(&s, &bad).is_err(), "{bad}");
        }
        assert_eq!(s["additionalProperties"], false);
    }

    #[test]
    fn defaults_said_are_the_configs_own() {
        let d = crate::config::default_file();
        let mut checked = 0;
        fn walk(at: &str, keys: &[Key], d: &Value, checked: &mut usize) {
            for k in keys {
                let p = if at.is_empty() {
                    k.name.to_string()
                } else {
                    format!("{at}.{}", k.name)
                };
                let Some(v) = p.split('.').try_fold(d, |v, s| v.get(s)) else {
                    continue;
                };
                if let Ty::Obj(sub) = k.ty {
                    walk(&p, sub, d, checked);
                } else if let Ok(want) = serde_json::from_str::<Value>(k.default) {
                    assert_eq!(&want, v, "{p}");
                    *checked += 1;
                }
            }
        }
        walk("", TOP, &d, &mut checked);
        assert!(checked >= 15, "{checked}");
    }

    #[test]
    fn ensure_writes_it_once_and_again_when_stale() {
        let tmp = tempfile::tempdir().unwrap();
        let home = Home::at(tmp.path().join("relay"));
        assert!(ensure(&home).unwrap(), "missing: written");
        assert!(!ensure(&home).unwrap(), "the same: left");
        std::fs::write(path(&home), "{}").unwrap();
        assert!(ensure(&home).unwrap(), "stale: written");
        let v: Value = serde_json::from_str(&std::fs::read_to_string(path(&home)).unwrap()).unwrap();
        assert_eq!(v, json());
        assert_eq!(
            std::fs::read_to_string(crate::config_guide::path(&home)).unwrap(),
            crate::config_guide::text(),
            "and the guide beside it"
        );
        std::fs::write(crate::config_guide::path(&home), "old").unwrap();
        assert!(ensure(&home).unwrap(), "the guide stale: written");
        assert!(!ensure(&home).unwrap(), "both the same: left");
    }

    #[test]
    fn the_reference_names_every_key() {
        let r = reference();
        for k in paths() {
            let last = k.rsplit('.').next().unwrap();
            assert!(r.contains(&format!("| `{last}` |")), "{k}");
        }
        assert!(r.contains("### `reader.groups[]`"), "{r}");
    }
}
