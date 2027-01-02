//! `config.json` in the Relay home: the harnesses `new` offers, the header
//! badges, the setup changes you declined, and how the list stands — its grouping, its toggles, and what you
//! moved, hid, pinned, renamed and coloured, and the projects you added; the keys you set (`keys`) and what the
//! reader never asks you to read (`reader.ignore`) and the groups it puts the rest in (`reader.groups`). Strict: a field this does not know is an error, not something to carry
//! along; but `$schema`, which names `config.schema.json` for an editor
//! (`schema`, where every key is described).

use crate::keys::{Keys, KeysFile};
use anyhow::{Context as _, Result};
use jiff::Timestamp;
use rl_core::Home;
use rl_detect::Registry;
use rl_detect::registry::find_bin;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// What `new` offers, by profile name. Default: every agent in the
    /// registry whose binary is on `PATH`.
    pub harnesses: Vec<String>,
    /// `gh-pr` (`prs`), and the badge commands a project header runs.
    /// Default: `["gh-pr"]`.
    pub badges: Vec<String>,
    pub setup: SetupPrefs,
    pub list: ListPrefs,
    /// `detach`, `read` and `back` (`keys`), checked as they were read.
    pub keys: Keys,
    pub reader: ReaderPrefs,
    /// `$schema`, as you wrote it: kept, never added.
    pub schema: Option<String>,
}

/// The reader's section.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ReaderPrefs {
    /// Regexes over a markdown file's path under its checkout's root that
    /// make one a session wrote not one to read (`docs::Ignore`). Left out:
    /// `docs::IGNORE`. A list given replaces them; one that is no regex is
    /// passed over and said.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ignore: Option<Vec<String>>,
    /// The groups the files to read fall in (`docs::Groups`), in order: a
    /// file is the first's whose regex matches its path under its
    /// checkout's root, else the implicit `rest`'s. None: one list, no tabs.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<GroupPrefs>,
}

/// One of `reader.groups`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroupPrefs {
    /// Its tab's name: unique, not empty, not `all`. `rest` names the
    /// implicit group of what no other matches: it may set `quiet` only.
    pub name: String,
    /// Regexes over a path under its checkout's root; one that is no regex
    /// is passed over and said, as `ignore`'s are.
    #[serde(rename = "match", default, skip_serializing_if = "Vec::is_empty")]
    pub matches: Vec<String>,
    /// Its files never want you: listed and marked, never counted.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub quiet: bool,
}

/// The implicit group of what no group of `reader.groups` matches.
pub const REST: &str = "rest";
/// The picker's tab of every group's files: no group's name.
pub const ALL: &str = "all";

impl ReaderPrefs {
    fn is_empty(&self) -> bool {
        self.ignore.is_none() && self.groups.is_empty()
    }

    /// What is wrong with `groups`: a name empty, taken twice, or `all`, or
    /// a `match` on `rest`.
    fn check(&self) -> std::result::Result<(), String> {
        let mut seen = std::collections::HashSet::new();
        for g in &self.groups {
            let n = g.name.trim();
            if n.is_empty() {
                return Err("reader.groups: a group's name is empty".into());
            }
            if n == ALL {
                return Err(format!(
                    "reader.groups: {ALL:?} is the picker's tab of every file, not a group's name"
                ));
            }
            if !seen.insert(n) {
                return Err(format!("reader.groups: {n:?} is named twice"));
            }
            if n == REST && !g.matches.is_empty() {
                return Err(format!(
                    "reader.groups: {REST:?} is what no group matches: it takes \"quiet\" only, not \"match\""
                ));
            }
        }
        Ok(())
    }
}

/// What you told setup.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct SetupPrefs {
    /// The changes you unticked in the wizard, by id (`setup::Part::id`:
    /// `codex/mcp`): never made, and never
    /// named as needed, until you tick them again.
    pub declined: Vec<String>,
    /// ctrl+g annotates the agent's last reply (`rl edit`): Relay's editor
    /// in Claude's user settings and in those of the sessions it holds, and
    /// in the environment of the Codex and agy sessions it starts or
    /// attaches. Off until `rl setup` turns it on.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub annotate: bool,
    /// The editor Claude's settings named before Relay's (`env.VISUAL`):
    /// what `rl edit` opens a file that is not a prompt in, and what `rl
    /// setup --remove` puts back.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub editor_was: Option<String>,
    /// Your own editor as `rl setup` found it in its shell (`$VISUAL`,
    /// else `$EDITOR`, not Relay's) where Claude's settings had none of
    /// yours: what `rl edit` falls back to inside Claude, whose settings
    /// hide your shell's `VISUAL`. Never put back into them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub editor_found: Option<String>,
    /// How a release install keeps up with new releases (`crate::update`):
    /// set by the `Update automatically` row on `rl setup`'s first
    /// screen. None (never asked): as `Notify`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub update: Option<UpdateMode>,
}

impl SetupPrefs {
    fn is_empty(&self) -> bool {
        self.declined.is_empty()
            && !self.annotate
            && self.editor_was.is_none()
            && self.editor_found.is_none()
            && self.update.is_none()
    }

    /// How updates go: `update`, else `Notify`.
    pub fn update_mode(&self) -> UpdateMode {
        self.update.unwrap_or(UpdateMode::Notify)
    }
}

/// How a release install keeps up with new releases.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UpdateMode {
    /// Checked once a day while the list runs, and installed.
    Auto,
    /// Checked once a day; the footer says a release is out (`/update`).
    Notify,
    /// Never checked.
    Off,
}

/// How the list groups its rows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Grouping {
    /// Under their project folders, as the list always had them.
    #[default]
    Project,
    /// Under Needs input · Working · Done, as `claude agents` has them.
    State,
    /// Under the topics you filed them in.
    Topic,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ListPrefs {
    pub grouping: Grouping,
    pub show_agents: bool,
    pub show_shells: bool,
    pub show_hidden: bool,
    /// Rows in the order you put them, per project; and the projects'.
    pub order: Vec<Order>,
    /// What you hid, by key, and when.
    pub hidden: Vec<Hidden>,
    /// Row keys, in the order they were pinned.
    pub pins: Vec<String>,
    /// Your names for rows (by key) and projects (`g:<folder>`).
    pub names: BTreeMap<String, String>,
    /// Your colours for rows (by key), by name; a harness's own colour for
    /// a row wins over it.
    pub colors: BTreeMap<String, String>,
    /// What a line typed on the command line starts when its first word
    /// names no harness: `shell` (`SHELL_DEFAULT`), or an agent harness by
    /// its profile name (`claude`), the whole line its prompt.
    pub default: String,
    /// Folders you added (`/project`): each a project on the list, with a
    /// header even with nothing in it. In the order they were added.
    pub projects: Vec<String>,
    /// The topic each row is filed under, by row key. One per row.
    pub topic_of: BTreeMap<String, String>,
    /// The topics in use, in the order they were first named, each with the
    /// colour it was given. A topic lives while some row is filed under it.
    pub topics: Vec<Topic>,
}

/// A topic and the colour it was given.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Topic {
    pub name: String,
    pub color: String,
}

/// `list.default` for a typed line run in a shell.
pub const SHELL_DEFAULT: &str = "shell";

impl Default for ListPrefs {
    fn default() -> Self {
        Self {
            grouping: Grouping::Project,
            show_agents: true,
            show_shells: true,
            show_hidden: false,
            order: Vec::new(),
            hidden: Vec::new(),
            pins: Vec::new(),
            names: BTreeMap::new(),
            colors: BTreeMap::new(),
            default: SHELL_DEFAULT.into(),
            projects: Vec::new(),
            topic_of: BTreeMap::new(),
            topics: Vec::new(),
        }
    }
}

impl ListPrefs {
    /// What was kept for the row `key` — your name for it, its colour,
    /// topic, pin, place, hiding — let go of once the row is.
    pub fn forget(&mut self, key: &str) {
        self.names.remove(key);
        self.colors.remove(key);
        self.topic_of.remove(key);
        self.prune_topics();
        self.pins.retain(|k| k != key);
        self.hidden.retain(|h| h.key != key);
        for o in &mut self.order {
            o.rows.retain(|k| k != key);
        }
        self.order.retain(|o| !o.rows.is_empty());
    }

    /// A session its harness carried on under a new row (`from` → `to`:
    /// Claude's `--resume … --bg` starts a new session on the same
    /// conversation): what you kept for the old row — your name for it, its
    /// pin, its colour, its place — is the new row's now, and the old row is
    /// hidden as `/hide` hides it, so the list shows one. Nothing is removed
    /// from the harness.
    pub fn carry(&mut self, from: &str, to: &str, at: Timestamp) {
        if from == to {
            return;
        }
        if let Some(name) = self.names.remove(from) {
            self.names.insert(to.to_string(), name);
        }
        if let Some(c) = self.colors.remove(from) {
            self.colors.insert(to.to_string(), c);
        }
        // Where it stood, the new row stands; a new row with a place already
        // keeps that one.
        let had = |rows: &Vec<String>| rows.iter().any(|k| k == to);
        if had(&self.pins) {
            self.pins.retain(|k| k != from);
        } else {
            for k in self.pins.iter_mut().filter(|k| *k == from) {
                *k = to.to_string();
            }
        }
        for o in &mut self.order {
            if had(&o.rows) {
                o.rows.retain(|k| k != from);
            } else {
                for k in o.rows.iter_mut().filter(|k| *k == from) {
                    *k = to.to_string();
                }
            }
        }
        if let Some(t) = self.topic_of.remove(from) {
            self.topic_of.entry(to.to_string()).or_insert(t);
        }
        self.prune_topics();
        self.hide(from, at);
    }

    /// Hides a row or a project, from `at` on.
    pub fn hide(&mut self, key: &str, at: Timestamp) {
        self.hidden.retain(|h| h.key != key);
        self.hidden.push(Hidden { key: key.into(), at });
    }

    /// Files a row under a topic, or with `None` takes it out of its topic.
    /// A name matching a topic already there, whatever its case, is that
    /// topic, kept as first spelled; a new one goes last, with the palette
    /// colour after the last topic's. Returns the topic's spelling. A topic
    /// left with no row is gone.
    pub fn set_topic(&mut self, key: &str, name: Option<&str>) -> Option<String> {
        let kept = name.map(|n| match self.topics.iter().find(|t| t.name.eq_ignore_ascii_case(n)) {
            Some(t) => t.name.clone(),
            None => {
                let palette = crate::colour::PALETTE;
                let after = self
                    .topics
                    .last()
                    .and_then(|t| palette.iter().position(|c| *c == t.color))
                    .map_or(0, |i| i + 1);
                self.topics.push(Topic {
                    name: n.to_string(),
                    color: palette[after % palette.len()].to_string(),
                });
                n.to_string()
            }
        });
        match &kept {
            Some(n) => {
                self.topic_of.insert(key.to_string(), n.clone());
            }
            None => {
                self.topic_of.remove(key);
            }
        }
        self.prune_topics();
        kept
    }

    /// The topic a row is filed under.
    pub fn topic(&self, key: &str) -> Option<&Topic> {
        let name = self.topic_of.get(key)?;
        self.topics.iter().find(|t| &t.name == name)
    }

    /// Lets go of the topics no row is filed under.
    pub fn prune_topics(&mut self) {
        let of = &self.topic_of;
        self.topics.retain(|t| of.values().any(|n| n == &t.name));
    }
}

/// A project's rows in the order you put them, first on top — or, under
/// `Order::PROJECTS`, the projects themselves.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Order {
    /// The project's header key, `g:<folder>`; or `Order::PROJECTS`.
    pub group: String,
    /// Row keys; under `Order::PROJECTS`, header keys.
    #[serde(default)]
    pub rows: Vec<String>,
}

impl Order {
    /// The order the projects stand in: nothing a header's key could be.
    pub const PROJECTS: &'static str = "projects";
}

/// Something you hid: a row by its key, or a project by `g:<folder>`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hidden {
    pub key: String,
    pub at: Timestamp,
}

/// The file as it is written: `harnesses` left out means "whatever is found".
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(rename = "$schema", default, skip_serializing_if = "Option::is_none")]
    schema: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    harnesses: Option<Vec<String>>,
    #[serde(default = "default_badges")]
    badges: Vec<String>,
    #[serde(default, skip_serializing_if = "SetupPrefs::is_empty")]
    setup: SetupPrefs,
    #[serde(default)]
    list: ListPrefs,
    #[serde(default, skip_serializing_if = "KeysFile::is_default")]
    keys: KeysFile,
    #[serde(default, skip_serializing_if = "ReaderPrefs::is_empty")]
    reader: ReaderPrefs,
}

fn default_badges() -> Vec<String> {
    vec!["gh-pr".into()]
}

/// Every agent in the home's registry whose binary is on `PATH`.
pub fn found_harnesses(home: &Home) -> Vec<String> {
    let registry = Registry::load(home).unwrap_or_else(|_| Registry::builtin());
    registry
        .agents()
        .filter(|p| find_bin(&p.bins).is_some())
        .map(|p| p.name.clone())
        .collect()
}

impl Config {
    /// The file in `home`, or the defaults where there is none.
    pub fn load(home: &Home) -> Result<Config> {
        let path = home.config_json();
        let file: File = match rl_core::atomic::read_json(&path).with_context(|| format!("{}", path.display()))? {
            Some(file) => file,
            None => File {
                schema: None,
                harnesses: None,
                badges: default_badges(),
                setup: SetupPrefs::default(),
                list: ListPrefs::default(),
                keys: KeysFile::default(),
                reader: ReaderPrefs::default(),
            },
        };
        file.reader
            .check()
            .map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
        let keys = Keys::parse(&file.keys).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
        if let Some((k, v)) = file.list.colors.iter().find(|(_, v)| crate::colour::parse(v).is_none()) {
            anyhow::bail!(
                "{}: colour {v:?} for {k:?} is not a name (red, blue, ...) or #rrggbb",
                path.display()
            );
        }
        let d = &file.list.default;
        if d != SHELL_DEFAULT {
            let registry = Registry::load(home).unwrap_or_else(|_| Registry::builtin());
            if !registry.agents().any(|p| p.name == *d) {
                anyhow::bail!(
                    "{}: list.default {d:?} is not {SHELL_DEFAULT:?} or an agent harness",
                    path.display()
                );
            }
        }
        Ok(Config {
            harnesses: file.harnesses.unwrap_or_else(|| found_harnesses(home)),
            badges: file.badges,
            setup: file.setup,
            list: file.list,
            keys,
            reader: file.reader,
            schema: file.schema,
        })
    }

    /// Changes the file as it stands now, one process at a time, so several
    /// at once lose none of their changes; the config as it then is. Written
    /// only where that changed it, or there is none yet. A file that does not
    /// read is an error and left as it is, `change` not run.
    pub fn change(home: &Home, change: impl FnOnce(&mut Config)) -> Result<Config> {
        rl_core::atomic::locked(&home.config_json(), || {
            let mut config = Config::load(home)?;
            let was = config.clone();
            change(&mut config);
            if config != was || !home.config_json().exists() {
                config.save(home)?;
            }
            Ok(config)
        })
        .context("config.json")?
    }

    /// Writes it atomically. Harnesses that are just what is found are left
    /// out, so an agent installed later is offered too.
    pub fn save(&self, home: &Home) -> Result<()> {
        let harnesses = (self.harnesses != found_harnesses(home)).then(|| self.harnesses.clone());
        let file = File {
            schema: self.schema.clone(),
            harnesses,
            badges: self.badges.clone(),
            setup: self.setup.clone(),
            list: self.list.clone(),
            keys: self.keys.file(),
            reader: self.reader.clone(),
        };
        std::fs::create_dir_all(home.path())?;
        rl_core::atomic::write_json(&home.config_json(), &file)?;
        Ok(())
    }
}

/// A `File` with every field set, as written: what `schema` must describe.
#[cfg(test)]
pub(crate) fn full_file() -> serde_json::Value {
    let mut list = ListPrefs {
        show_hidden: true,
        default: "claude".into(),
        projects: vec!["/w/docs".into()],
        pins: vec!["r:a".into()],
        ..ListPrefs::default()
    };
    list.order.push(Order {
        group: "g:/w".into(),
        rows: vec!["r:a".into()],
    });
    list.hidden.push(Hidden {
        key: "g:/w/old".into(),
        at: "2026-11-07T10:00:00Z".parse().unwrap(),
    });
    list.names.insert("r:a".into(), "a".into());
    list.colors.insert("r:a".into(), "pink".into());
    list.set_topic("r:a", Some("billing"));
    let file = File {
        schema: None,
        harnesses: Some(vec!["claude".into()]),
        badges: default_badges(),
        setup: SetupPrefs {
            declined: vec!["claude/hooks".into()],
            annotate: true,
            editor_was: Some("hx".into()),
            editor_found: Some("code -w".into()),
            update: Some(UpdateMode::Auto),
        },
        list,
        keys: KeysFile {
            detach: "ctrl+g".into(),
            ..KeysFile::default()
        },
        reader: ReaderPrefs {
            ignore: Some(vec!["^x/".into()]),
            groups: vec![GroupPrefs {
                name: "plans".into(),
                matches: vec!["^plans/".into()],
                quiet: true,
            }],
        },
    };
    serde_json::to_value(&file).expect("a config")
}

/// The defaults, as they would be written in full (no field left out).
#[cfg(test)]
pub(crate) fn default_file() -> serde_json::Value {
    serde_json::json!({
        "badges": default_badges(),
        "setup": SetupPrefs::default(),
        "list": ListPrefs::default(),
        "keys": KeysFile::default(),
        "reader": {
            "ignore": crate::docs::IGNORE,
            "groups": [],
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_that_cannot_read_the_file_leaves_it_and_one_that_changes_nothing_does_not_write() {
        let (_t, home) = home();
        Config::change(&home, |_| ()).unwrap();
        let at = || std::fs::metadata(home.config_json()).unwrap().modified().unwrap();
        let was = at();
        Config::change(&home, |_| ()).unwrap();
        assert_eq!(at(), was, "not written again");
        std::fs::write(home.config_json(), "{").unwrap();
        assert!(Config::change(&home, |_| panic!("not run")).is_err());
        assert_eq!(std::fs::read_to_string(home.config_json()).unwrap(), "{");
    }

    #[test]
    fn carry_onto_a_row_with_a_topic_lets_go_of_the_sources_emptied_one() {
        let mut p = ListPrefs::default();
        p.set_topic("r:a", Some("billing"));
        p.set_topic("r:b", Some("auth"));
        p.carry("r:a", "r:b", Timestamp::now());
        assert_eq!(p.topic_of.get("r:b").map(String::as_str), Some("auth"));
        assert!(p.topics.iter().all(|t| t.name != "billing"), "no row names it");
    }

    #[test]
    fn topics_are_one_per_row_and_kept_while_a_row_names_them() {
        let mut p = ListPrefs::default();
        assert_eq!(p.set_topic("r:a", Some("billing")).as_deref(), Some("billing"));
        assert_eq!(
            p.set_topic("r:b", Some("Billing")).as_deref(),
            Some("billing"),
            "same topic, first spelling"
        );
        assert_eq!(p.topics.len(), 1);
        let first = p.topics[0].color.clone();
        p.set_topic("r:c", Some("auth"));
        assert_ne!(p.topics[1].color, first, "next colour");
        p.carry("r:a", "n:claude:x", Timestamp::now());
        assert_eq!(p.topic_of.get("n:claude:x").map(String::as_str), Some("billing"));
        assert_eq!(p.topic("n:claude:x").map(|t| t.color.as_str()), Some(first.as_str()));
        p.set_topic("r:c", None);
        assert!(p.topics.iter().all(|t| t.name != "auth"), "emptied topic is gone");
    }

    #[test]
    fn a_schema_is_kept_and_nothing_else_unknown_is() {
        let (_t, home) = home();
        std::fs::create_dir_all(home.path()).unwrap();
        std::fs::write(
            home.config_json(),
            r#"{"$schema": "./config.schema.json", "list": {"show_hidden": true}}"#,
        )
        .unwrap();
        let c = Config::load(&home).unwrap();
        assert_eq!(c.schema.as_deref(), Some("./config.schema.json"));
        c.save(&home).unwrap();
        let text = std::fs::read_to_string(home.config_json()).unwrap();
        assert!(text.contains(r#""$schema": "./config.schema.json""#), "{text}");
        std::fs::write(home.config_json(), r#"{"list": {}}"#).unwrap();
        Config::load(&home).unwrap().save(&home).unwrap();
        let text = std::fs::read_to_string(home.config_json()).unwrap();
        assert!(!text.contains("$schema"), "never added: {text}");
        std::fs::write(home.config_json(), r#"{"$id": "x"}"#).unwrap();
        assert!(Config::load(&home).is_err());
    }

    fn home() -> (tempfile::TempDir, Home) {
        let tmp = tempfile::tempdir().unwrap();
        let home = Home::at(tmp.path().join("relay"));
        (tmp, home)
    }

    #[test]
    fn no_file_is_the_defaults() {
        let (_t, home) = home();
        let c = Config::load(&home).unwrap();
        assert_eq!(c.badges, ["gh-pr"]);
        assert_eq!(c.list, ListPrefs::default());
        assert!(c.list.show_agents && c.list.show_shells && !c.list.show_hidden);
        assert_eq!(c.list.grouping, Grouping::Project);
    }

    #[test]
    fn prefs_round_trip() {
        let (_t, home) = home();
        let mut c = Config::load(&home).unwrap();
        c.harnesses = vec!["claude".into(), "codex".into()];
        c.list.grouping = Grouping::State;
        c.list.show_shells = false;
        c.list.order.push(Order {
            group: "g:/w/api".into(),
            rows: vec!["r:a".into(), "n:claude:1".into()],
        });
        c.list.hidden.push(Hidden {
            key: "g:/w/web".into(),
            at: "2026-11-07T10:00:00Z".parse().unwrap(),
        });
        c.list.pins.push("r:a".into());
        c.list.names.insert("g:/w/api".into(), "the api".into());
        c.list.colors.insert("r:a".into(), "pink".into());
        c.setup.declined.push("codex/mcp".into());
        c.list.default = "codex".into();
        c.list.projects = vec!["/w/docs".into(), "/w/api".into()];
        c.save(&home).unwrap();
        assert_eq!(Config::load(&home).unwrap(), c);
    }

    #[test]
    fn projects_round_trip_and_default_to_none() {
        let (_t, home) = home();
        std::fs::create_dir_all(home.path()).unwrap();
        std::fs::write(home.config_json(), r#"{"list": {"pins": []}}"#).unwrap();
        assert!(
            Config::load(&home).unwrap().list.projects.is_empty(),
            "none when left out"
        );
        std::fs::write(home.config_json(), r#"{"list": {"projects": ["/w/b", "/w/a"]}}"#).unwrap();
        let c = Config::load(&home).unwrap();
        assert_eq!(c.list.projects, ["/w/b", "/w/a"], "in the order added");
        c.save(&home).unwrap();
        let text = std::fs::read_to_string(home.config_json()).unwrap();
        assert!(text.contains("\"projects\""), "{text}");
        assert_eq!(Config::load(&home).unwrap(), c);
        std::fs::write(home.config_json(), r#"{"list": {"projects": "/w/a"}}"#).unwrap();
        assert!(Config::load(&home).is_err(), "a list, not one");
    }

    #[test]
    fn a_config_from_before_colours_still_loads() {
        let (_t, home) = home();
        std::fs::create_dir_all(home.path()).unwrap();
        std::fs::write(
            home.config_json(),
            r#"{"list": {"pins": ["r:a"], "names": {"r:a": "x"}}}"#,
        )
        .unwrap();
        let c = Config::load(&home).unwrap();
        assert!(c.list.colors.is_empty());
        assert_eq!(c.list.pins, ["r:a"]);
    }

    #[test]
    fn a_hex_colour_loads_and_a_bad_one_is_an_error_naming_it() {
        let (_t, home) = home();
        std::fs::create_dir_all(home.path()).unwrap();
        std::fs::write(home.config_json(), r##"{"list": {"colors": {"r:a": "#ff8800"}}}"##).unwrap();
        assert_eq!(Config::load(&home).unwrap().list.colors["r:a"], "#ff8800");
        std::fs::write(home.config_json(), r##"{"list": {"colors": {"r:a": "#ff88"}}}"##).unwrap();
        let e = format!("{:#}", Config::load(&home).unwrap_err());
        assert!(e.contains("r:a") && e.contains("#ff88"), "{e}");
    }

    #[test]
    fn the_default_is_a_shell_or_an_agent_harness_and_nothing_else() {
        let (_t, home) = home();
        std::fs::create_dir_all(home.path()).unwrap();
        assert_eq!(Config::load(&home).unwrap().list.default, "shell");
        for ok in ["shell", "claude", "codex", "antigravity"] {
            std::fs::write(home.config_json(), format!(r#"{{"list": {{"default": "{ok}"}}}}"#)).unwrap();
            assert_eq!(Config::load(&home).unwrap().list.default, ok);
        }
        for bad in ["sh", "nope", "generic", ""] {
            std::fs::write(home.config_json(), format!(r#"{{"list": {{"default": "{bad}"}}}}"#)).unwrap();
            let e = format!("{:#}", Config::load(&home).unwrap_err());
            assert!(e.contains("list.default"), "{bad}: {e}");
        }
        std::fs::write(home.config_json(), r#"{"list": {"default": 1}}"#).unwrap();
        assert!(Config::load(&home).is_err(), "a name, not a number");
    }

    #[test]
    fn keys_default_load_and_save_and_a_bad_one_says_which() {
        let (_t, home) = home();
        std::fs::create_dir_all(home.path()).unwrap();
        assert_eq!(Config::load(&home).unwrap().keys, Keys::default());
        std::fs::write(
            home.config_json(),
            r#"{"keys": {"detach": "ctrl+g", "read": "ctrl+_", "back": "q"}}"#,
        )
        .unwrap();
        let c = Config::load(&home).unwrap();
        assert_eq!(
            (c.keys.detach.label(), c.keys.read.label(), c.keys.back.label()),
            ("ctrl+g".into(), "ctrl+_".into(), "q".into())
        );
        c.save(&home).unwrap();
        assert_eq!(Config::load(&home).unwrap(), c);
        std::fs::write(home.config_json(), r#"{"keys": {"read": "ctrl+]"}}"#).unwrap();
        assert_eq!(Config::load(&home).unwrap().keys, Keys::default(), "the rest default");
        for (bad, says) in [
            (r#"{"keys": {"detach": "]"}}"#, "keys.detach"),
            (r#"{"keys": {"read": "alt+r"}}"#, "keys.read"),
            (r#"{"keys": {"back": "hyper+x"}}"#, "keys.back"),
            (r#"{"keys": {"read": "ctrl+4"}}"#, "same key"),
        ] {
            std::fs::write(home.config_json(), bad).unwrap();
            let e = format!("{:#}", Config::load(&home).unwrap_err());
            assert!(e.contains(says), "{bad}: {e}");
        }
        std::fs::write(home.config_json(), r#"{"keys": {"bogus": "ctrl+g"}}"#).unwrap();
        assert!(Config::load(&home).is_err());
        // Left out when they are the defaults.
        std::fs::write(home.config_json(), "{}").unwrap();
        Config::load(&home).unwrap().save(&home).unwrap();
        let text = std::fs::read_to_string(home.config_json()).unwrap();
        assert!(!text.contains("keys") && !text.contains("reader"), "{text}");
    }

    #[test]
    fn reader_ignore_round_trips_and_plans_are_no_more() {
        let (_t, home) = home();
        std::fs::create_dir_all(home.path()).unwrap();
        assert_eq!(Config::load(&home).unwrap().reader.ignore, None);
        std::fs::write(home.config_json(), r#"{"reader": {"ignore": ["^drafts/"]}}"#).unwrap();
        let c = Config::load(&home).unwrap();
        assert_eq!(c.reader.ignore.as_deref(), Some(&["^drafts/".to_string()][..]));
        c.save(&home).unwrap();
        assert_eq!(Config::load(&home).unwrap(), c);
        for text in [
            r#"{"reader": {"plans": ["^plans/"]}}"#,
            r#"{"reader": {"ignores": []}}"#,
        ] {
            std::fs::write(home.config_json(), text).unwrap();
            assert!(Config::load(&home).is_err(), "{text}");
        }
    }

    #[test]
    fn reader_groups_round_trip_and_a_bad_name_or_field_is_an_error() {
        let (_t, home) = home();
        std::fs::create_dir_all(home.path()).unwrap();
        assert!(Config::load(&home).unwrap().reader.groups.is_empty(), "none: no tabs");
        std::fs::write(
            home.config_json(),
            r#"{"reader": {"groups": [
                {"name": "plans", "match": ["^docs/superpowers/", "(^|/)PLAN\\.md$"]},
                {"name": "docs", "match": ["^docs/"], "quiet": true},
                {"name": "rest", "quiet": true},
                {"name": "odd", "match": ["("]}
            ]}}"#,
        )
        .unwrap();
        let c = Config::load(&home).expect("a bad regex is said, not refused");
        let g = &c.reader.groups;
        assert_eq!(
            g.iter()
                .map(|g| (g.name.as_str(), g.matches.len(), g.quiet))
                .collect::<Vec<_>>(),
            [
                ("plans", 2, false),
                ("docs", 1, true),
                ("rest", 0, true),
                ("odd", 1, false)
            ]
        );
        assert_eq!(g[0].matches[1], r"(^|/)PLAN\.md$");
        c.save(&home).unwrap();
        assert_eq!(Config::load(&home).unwrap(), c);
        let text = std::fs::read_to_string(home.config_json()).unwrap();
        assert!(text.contains("\"match\"") && !text.contains("\"matches\""), "{text}");
        for (bad, says) in [
            (r#"[{"name": "a", "match": []}, {"name": "a"}]"#, "named twice"),
            (r#"[{"name": "", "match": ["x"]}]"#, "empty"),
            (r#"[{"name": "  "}]"#, "empty"),
            (r#"[{"name": "all", "match": ["x"]}]"#, "\"all\""),
            (r#"[{"name": "rest", "match": ["x"]}]"#, "\"rest\""),
        ] {
            std::fs::write(home.config_json(), format!(r#"{{"reader": {{"groups": {bad}}}}}"#)).unwrap();
            let e = format!("{:#}", Config::load(&home).unwrap_err());
            assert!(e.contains("reader.groups") && e.contains(says), "{bad}: {e}");
        }
        for bad in [
            r#"[{"name": "a", "matches": ["x"]}]"#,
            r#"[{"name": "a", "match": "x"}]"#,
            r#"[{"match": ["x"]}]"#,
            r#"{"plans": ["x"]}"#,
        ] {
            std::fs::write(home.config_json(), format!(r#"{{"reader": {{"groups": {bad}}}}}"#)).unwrap();
            assert!(Config::load(&home).is_err(), "{bad}");
        }
    }

    #[test]
    fn unknown_fields_are_an_error() {
        let (_t, home) = home();
        std::fs::create_dir_all(home.path()).unwrap();
        for text in [
            r#"{"bogus": 1}"#,
            r#"{"list": {"grouping": "project", "bogus": true}}"#,
            r#"{"list": {"order": [{"group": "g:/w", "rows": [], "bogus": 1}]}}"#,
            r#"{"list": {"grouping": "folder"}}"#,
            r#"{"setup": {"declined": [], "bogus": 1}}"#,
        ] {
            std::fs::write(home.config_json(), text).unwrap();
            assert!(Config::load(&home).is_err(), "{text}");
        }
        std::fs::write(home.config_json(), r#"{"list": {"show_hidden": true}}"#).unwrap();
        let c = Config::load(&home).unwrap();
        assert!(c.list.show_hidden && c.list.show_agents, "the rest default");
    }

    #[test]
    fn config_rejects_unknown_setup_key_still() {
        let (_t, home) = home();
        std::fs::create_dir_all(home.path()).unwrap();
        std::fs::write(
            home.config_json(),
            r#"{"setup": {"declined": [], "annotate": true, "editor_was": "hx", "editor_found": "code -w"}}"#,
        )
        .unwrap();
        let c = Config::load(&home).unwrap();
        assert!(c.setup.annotate);
        assert_eq!(c.setup.editor_was.as_deref(), Some("hx"));
        assert_eq!(c.setup.editor_found.as_deref(), Some("code -w"));
        c.save(&home).unwrap();
        assert_eq!(Config::load(&home).unwrap(), c, "round trip");
        // Off, and nothing was: neither written.
        let mut off = c.clone();
        off.setup.annotate = false;
        off.setup.editor_was = None;
        off.setup.editor_found = None;
        off.save(&home).unwrap();
        assert!(!std::fs::read_to_string(home.config_json()).unwrap().contains("setup"));
        assert!(!Config::load(&home).unwrap().setup.annotate, "off by default");
        for text in [
            r#"{"setup": {"annotate": true, "bogus": 1}}"#,
            r#"{"setup": {"annotate": "yes"}}"#,
        ] {
            std::fs::write(home.config_json(), text).unwrap();
            assert!(Config::load(&home).is_err(), "{text}");
        }
    }
}
