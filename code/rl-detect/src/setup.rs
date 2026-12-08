//! What `rl setup` does for one harness, part by part (`Harness::setup`):
//! its user hooks (`user_hooks`), Relay's MCP server in its own list of
//! servers (`mcp_entry`), and each key its profile's `settings` names in its
//! own global config (`settings`). Each part says how it stands against what
//! a run would leave (`need`, from its file alone: nothing written, no CLI
//! run), puts it there (`apply`), and takes Relay's out again (`remove`).
//!
//! Last, for a harness whose ctrl+g reaches its editor through its own user
//! settings (an `annotate` with `via: user-settings`, Claude's), Relay's
//! editor in them: `env.<editor>` set to `'<rl>' edit` (`editor_value`) in
//! the file its user hooks go in. Edited as the rest are: read, the key
//! changed, written whole, everything else kept; a file that does not read
//! is left as it was. The editor it had before, where it was not Relay's,
//! is said (`apply_was`) for `rl setup` to keep and put back
//! (`remove_restoring`).

use crate::mcp_entry::{self, State, Want};
use crate::registry::{Annotate, Via};
use crate::sessions::UserHooks;
use crate::{settings, user_hooks};
use anyhow::{Result, anyhow, bail};
use serde_json::{Map, Value};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// What a part is, as `rl setup` names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum What {
    Hooks,
    /// The `relay` MCP server's entry.
    Mcp,
    /// A key of the harness's own global config not as Relay sets it: the
    /// key, and what its profile says of that (`← opens agents on`).
    Setting {
        key: String,
        says: String,
    },
    /// Relay's editor, for ctrl+g to annotate.
    Editor,
}

impl std::fmt::Display for What {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            What::Hooks => f.write_str("hooks"),
            What::Mcp => write!(f, "mcp {}", mcp_entry::SERVER),
            What::Setting { says, .. } => f.write_str(says),
            What::Editor => f.write_str("ctrl+g annotate"),
        }
    }
}

impl What {
    /// What it is called in `config.json`'s `setup.declined`, for the
    /// harness `h`: `codex/hooks`, `codex/mcp`,
    /// `claude/settings/leftArrowOpensAgents`, `claude/annotate`.
    pub fn id(&self, h: &str) -> String {
        match self {
            What::Hooks => format!("{h}/hooks"),
            What::Mcp => format!("{h}/mcp"),
            What::Setting { key, .. } => format!("{h}/settings/{key}"),
            What::Editor => format!("{h}/annotate"),
        }
    }
}

/// One part of a harness's setup, at the file it goes in.
#[derive(Debug, Clone)]
pub enum Part {
    /// Its user-level hooks, in this file.
    Hooks { hooks: UserHooks, file: PathBuf },
    /// Relay's MCP server, as its harness keeps it.
    Mcp(mcp_entry::Place),
    /// One key its profile's `settings` names, in this file.
    Setting { path: PathBuf, setting: settings::Setting },
    /// Relay's editor as `env.<var>` in this file, its user settings
    /// (`~/.claude/settings.json`); its value is `editor_value` of the `rl`
    /// a run is for.
    Editor { path: PathBuf, var: String },
}

impl Part {
    pub fn what(&self) -> What {
        match self {
            Part::Hooks { .. } => What::Hooks,
            Part::Mcp(_) => What::Mcp,
            Part::Setting { setting, .. } => What::Setting {
                key: setting.key.clone(),
                says: setting.check.clone(),
            },
            Part::Editor { .. } => What::Editor,
        }
    }

    /// The file it is in.
    pub fn file(&self) -> &Path {
        match self {
            Part::Hooks { file, .. } => file,
            Part::Mcp(m) => &m.path,
            Part::Setting { path, .. } | Part::Editor { path, .. } => path,
        }
    }

    /// Said beside what a run did with it (`gemini mcp format unverified`).
    pub fn note(&self) -> Option<&str> {
        match self {
            Part::Mcp(m) => m.note.as_deref(),
            _ => None,
        }
    }

    /// What the harness asks of you once it is put there, if anything.
    pub fn after_install(&self) -> Option<&str> {
        match self {
            Part::Hooks { hooks, .. } => hooks.after_install.as_deref(),
            _ => None,
        }
    }

    /// The harness's own command a run needs, where it is not on PATH
    /// (`claude mcp`).
    pub fn cli_missing(&self) -> Option<String> {
        match self {
            Part::Mcp(m) => m.cli_missing(),
            _ => None,
        }
    }

    /// How it stands against what `apply` would leave, from its file alone:
    /// None where it is so already. An error where `apply` would refuse the
    /// file.
    pub fn need(&self, want: &Want) -> Result<Option<State>> {
        match self {
            Part::Hooks { hooks, file } => {
                let rl = Path::new(&want.rl);
                if !user_hooks::install_needed(file, hooks, rl)? {
                    return Ok(None);
                }
                Ok(Some(if user_hooks::installed(file, hooks)? {
                    State::Stale {
                        was: user_hooks::programs(file, hooks)?.into_iter().find(|p| *p != want.rl),
                    }
                } else {
                    State::Missing
                }))
            }
            Part::Mcp(m) => m.need(want),
            Part::Setting { path, setting } => Ok((!one(path, setting).need()?.is_empty()).then_some(State::Missing)),
            Part::Editor { path, var } => {
                let doc = user_hooks::read(path)?.unwrap_or_default();
                let now = env_of(&doc, path)?.and_then(|e| e.get(var.as_str()));
                Ok((now.and_then(Value::as_str) != Some(editor_value(&want.rl).as_str())).then_some(State::Missing))
            }
        }
    }

    /// Puts it there, as its file is now. Whether anything changed.
    pub fn apply(&self, want: &Want) -> Result<bool> {
        match self {
            Part::Hooks { hooks, file } => {
                user_hooks::install(file, hooks, Path::new(&want.rl))?;
                Ok(true)
            }
            Part::Mcp(m) => m.register(want).map(|()| true),
            Part::Setting { path, setting } => Ok(!one(path, setting).apply()?.is_empty()),
            Part::Editor { .. } => self.apply_was(want).map(|(changed, _)| changed),
        }
    }

    /// `apply`, and for the editor what it was before, where that was
    /// yours (not empty, not Relay's): what `remove_restoring` puts back.
    pub fn apply_was(&self, want: &Want) -> Result<(bool, Option<String>)> {
        let Part::Editor { path, var } = self else {
            return self.apply(want).map(|changed| (changed, None));
        };
        let value = editor_value(&want.rl);
        let mut doc = user_hooks::read(path)?.unwrap_or_default();
        env_of(&doc, path)?;
        let Value::Object(env) = doc.entry("env").or_insert_with(|| Value::Object(Map::new())) else {
            unreachable!("checked: an object");
        };
        let had = env.get(var.as_str()).and_then(Value::as_str).map(String::from);
        if had.as_deref() == Some(value.as_str()) {
            return Ok((false, None));
        }
        env.insert(var.clone(), Value::String(value));
        user_hooks::write(path, &doc)?;
        Ok((true, had.filter(|h| !h.trim().is_empty() && !is_relays_editor(h))))
    }

    /// Takes Relay's out: its hooks, its server, its editor. A setting
    /// stays: it is yours by then. Whether anything changed.
    pub fn remove(&self) -> Result<bool> {
        match self {
            Part::Hooks { hooks, file } => user_hooks::uninstall(file, hooks),
            Part::Mcp(m) => m.remove(),
            Part::Setting { .. } => Ok(false),
            Part::Editor { .. } => self.remove_restoring(None),
        }
    }

    /// `remove`, the editor put back to `was` where one is given that is
    /// not Relay's; else its key goes (and `env` with it, left empty). An
    /// editor there that is not Relay's is left as it is.
    pub fn remove_restoring(&self, was: Option<&str>) -> Result<bool> {
        let Part::Editor { path, var } = self else {
            return self.remove();
        };
        let Some(mut doc) = user_hooks::read(path)? else {
            return Ok(false);
        };
        let Some(Value::Object(env)) = doc.get_mut("env") else {
            return Ok(false);
        };
        if !env
            .get(var.as_str())
            .and_then(Value::as_str)
            .is_some_and(is_relays_editor)
        {
            return Ok(false);
        }
        match was.filter(|w| !w.trim().is_empty() && !is_relays_editor(w)) {
            Some(w) => {
                env.insert(var.clone(), Value::String(w.to_string()));
            }
            None => {
                env.remove(var.as_str());
                if env.is_empty() {
                    doc.remove("env");
                }
            }
        }
        user_hooks::write(path, &doc)?;
        Ok(true)
    }

    /// The value a setting is set to, for words: `false`.
    pub fn value(&self) -> Option<String> {
        match self {
            Part::Setting { setting, .. } => Some(setting.value.to_string()),
            _ => None,
        }
    }
}

/// Relay's editor, for the `rl` at `rl`: `'<rl>' edit`, quoted as the
/// hooks' commands are.
pub fn editor_value(rl: &str) -> String {
    format!("'{}' edit", rl.replace('\'', "'\\''"))
}

/// Whether an editor's command is Relay's own (`'/…/rl' edit`, any `rl`'s).
pub fn is_relays_editor(cmd: &str) -> bool {
    let words: Vec<&str> = cmd.split_whitespace().collect();
    words.windows(2).any(|w| {
        let prog = w[0].trim_matches(['\'', '"']);
        w[1].trim_matches(['\'', '"']) == "edit" && prog.rsplit('/').next() == Some("rl")
    })
}

/// The file's `env`, which must be an object where it is there at all.
fn env_of<'a>(doc: &'a Map<String, Value>, path: &Path) -> Result<Option<&'a Map<String, Value>>> {
    match doc.get("env") {
        None => Ok(None),
        Some(Value::Object(m)) => Ok(Some(m)),
        Some(_) => bail!("{}: `env` is not an object; left as it was", path.display()),
    }
}

fn one(path: &Path, setting: &settings::Setting) -> settings::Place {
    settings::Place {
        path: path.to_path_buf(),
        set: vec![setting.clone()],
    }
}

/// The parts of the harness `name`: its `hooks` in their file, its MCP
/// `place`, its `settings` key by key, and last its editor where its
/// `annotate` goes through its user settings (the file its hooks go in) —
/// each in its file as `env` finds it. An error where one's file is not
/// known (`HOME` not set).
pub fn parts(
    name: &str,
    hooks: Option<&UserHooks>,
    mcp: Option<mcp_entry::Place>,
    settings: Option<&settings::Settings>,
    annotate: Option<&Annotate>,
    env: &dyn Fn(&str) -> Option<OsString>,
) -> Result<Vec<Part>> {
    let mut parts = Vec::new();
    if let Some(hooks) = hooks {
        let file = hooks
            .file(env)
            .ok_or_else(|| anyhow!("{name}: HOME is not set, so where its hooks file is is not known"))?;
        parts.push(Part::Hooks {
            hooks: hooks.clone(),
            file,
        });
    }
    if let Some(m) = mcp {
        parts.push(Part::Mcp(m));
    }
    if let Some(s) = settings {
        let path = s
            .file(env)
            .ok_or_else(|| anyhow!("{name}: HOME is not set, so where its global config is is not known"))?;
        parts.extend(s.set.iter().map(|setting| Part::Setting {
            path: path.clone(),
            setting: setting.clone(),
        }));
    }
    if let (Some(a), Some(hooks)) = (annotate.filter(|a| a.via == Via::UserSettings), hooks) {
        let path = hooks
            .file(env)
            .ok_or_else(|| anyhow!("{name}: HOME is not set, so where its user settings are is not known"))?;
        parts.push(Part::Editor {
            path,
            var: a.editor.clone(),
        });
    }
    Ok(parts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn want() -> Want {
        Want {
            rl: "/opt/relay/bin/rl".into(),
            relay_home: None,
        }
    }

    fn doc(p: &Path) -> Value {
        serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
    }

    fn editor(p: &Path) -> Part {
        Part::Editor {
            path: p.to_path_buf(),
            var: "VISUAL".into(),
        }
    }

    #[test]
    fn editor_part_need_apply_remove() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let p = editor(&path);
        assert_eq!(p.what(), What::Editor);
        assert_eq!(p.what().id("claude"), "claude/annotate");
        assert_eq!(p.what().to_string(), "ctrl+g annotate");
        assert_eq!(editor_value("/opt/relay/bin/rl"), "'/opt/relay/bin/rl' edit");

        // Your own VISUAL is returned, and put back.
        std::fs::write(&path, r#"{"z": 1, "env": {"VISUAL": "hx", "FOO": "1"}, "hooks": {}}"#).unwrap();
        assert_eq!(p.need(&want()).unwrap(), Some(State::Missing));
        assert_eq!(p.apply_was(&want()).unwrap(), (true, Some("hx".into())));
        assert_eq!(
            doc(&path),
            json!({"z": 1, "env": {"VISUAL": "'/opt/relay/bin/rl' edit", "FOO": "1"}, "hooks": {}})
        );
        assert_eq!(p.need(&want()).unwrap(), None);
        assert_eq!(p.apply_was(&want()).unwrap(), (false, None), "nothing to change");
        assert!(p.remove_restoring(Some("hx")).unwrap());
        assert_eq!(
            doc(&path),
            json!({"z": 1, "env": {"VISUAL": "hx", "FOO": "1"}, "hooks": {}})
        );
        assert!(!p.remove_restoring(Some("hx")).unwrap(), "yours: left be");

        // Without one, the key goes, and `env` with it where it is empty.
        std::fs::write(&path, r#"{"z": 1}"#).unwrap();
        assert_eq!(p.apply_was(&want()).unwrap(), (true, None));
        assert_eq!(doc(&path)["env"]["VISUAL"], json!("'/opt/relay/bin/rl' edit"));
        assert!(p.remove().unwrap());
        assert_eq!(doc(&path), json!({"z": 1}));

        // No file: made; one that does not read, or whose `env` is not an
        // object, left alone.
        std::fs::remove_file(&path).unwrap();
        assert_eq!(p.need(&want()).unwrap(), Some(State::Missing));
        assert!(!p.remove().unwrap());
        assert!(p.apply(&want()).unwrap());
        for bad in ["{ nope", r#"{"env": "x"}"#] {
            std::fs::write(&path, bad).unwrap();
            assert!(p.need(&want()).is_err() && p.apply(&want()).is_err(), "{bad}");
            assert_eq!(std::fs::read_to_string(&path).unwrap(), bad);
        }
    }

    #[test]
    fn relay_value_never_recorded_as_was() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let p = editor(&path);
        // Another rl's: brought up to date, and not yours to put back.
        std::fs::write(&path, r#"{"env": {"VISUAL": "'/old/place/rl' edit"}}"#).unwrap();
        assert_eq!(p.need(&want()).unwrap(), Some(State::Missing));
        assert_eq!(p.apply_was(&want()).unwrap(), (true, None));
        // A `was` that is Relay's is never put back: the key goes.
        assert!(p.remove_restoring(Some("'/old/place/rl' edit")).unwrap());
        assert_eq!(doc(&path), json!({}));
        assert!(is_relays_editor("rl edit") && is_relays_editor("'/x/rl' edit"));
        assert!(!is_relays_editor("code edit") && !is_relays_editor("hx"));
    }
}
