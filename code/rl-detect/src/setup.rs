//! What `rl setup` does for one harness, part by part (`Harness::setup`):
//! its user hooks (`user_hooks`), Relay's MCP server in its own list of
//! servers (`mcp_entry`), and each key its profile's `settings` names in its
//! own global config (`settings`), and Relay's skill (`SKILL`) where it
//! loads skills. Each part says how it stands against what
//! a run would leave (`need`, from its file alone: nothing written, no CLI
//! run), puts it there (`apply`), and takes Relay's out again (`remove`).

use crate::mcp_entry::{self, State, Want};
use crate::sessions::UserHooks;
use crate::{settings, user_hooks};
use anyhow::{Result, anyhow};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// What a part is, as `rl setup` names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum What {
    Hooks,
    /// The `relay` MCP server's entry.
    Mcp,
    /// Relay's skill, `relay-config/SKILL.md` in its skills folder.
    Skill,
    /// A key of the harness's own global config not as Relay sets it: the
    /// key, and what its profile says of that (`← opens agents on`).
    Setting {
        key: String,
        says: String,
    },
}

impl std::fmt::Display for What {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            What::Hooks => f.write_str("hooks"),
            What::Mcp => write!(f, "mcp {}", mcp_entry::SERVER),
            What::Skill => write!(f, "skill {SKILL}"),
            What::Setting { says, .. } => f.write_str(says),
        }
    }
}

impl What {
    /// What it is called in `config.json`'s `setup.declined`, for the
    /// harness `h`: `codex/hooks`, `codex/mcp`,
    /// `claude/settings/leftArrowOpensAgents`.
    pub fn id(&self, h: &str) -> String {
        match self {
            What::Hooks => format!("{h}/hooks"),
            What::Mcp => format!("{h}/mcp"),
            What::Skill => format!("{h}/skill"),
            What::Setting { key, .. } => format!("{h}/settings/{key}"),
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
    /// Relay's skill, at this `SKILL.md`.
    Skill { file: PathBuf },
}

/// The name of Relay's skill: its folder in a harness's skills folder, and
/// the `name` in its `SKILL.md`.
pub const SKILL: &str = "relay-config";

/// Whether `text` is Relay's skill: its frontmatter names it first.
fn is_ours(text: &str) -> bool {
    text.starts_with(&format!("---\nname: {SKILL}\n"))
}

impl Part {
    pub fn what(&self) -> What {
        match self {
            Part::Hooks { .. } => What::Hooks,
            Part::Mcp(_) => What::Mcp,
            Part::Skill { .. } => What::Skill,
            Part::Setting { setting, .. } => What::Setting {
                key: setting.key.clone(),
                says: setting.check.clone(),
            },
        }
    }

    /// The file it is in.
    pub fn file(&self) -> &Path {
        match self {
            Part::Hooks { file, .. } => file,
            Part::Mcp(m) => &m.path,
            Part::Setting { path, .. } => path,
            Part::Skill { file } => file,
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
            Part::Skill { file } => {
                let Some(want) = &want.skill else { return Ok(None) };
                Ok(match std::fs::read_to_string(file) {
                    Ok(have) if have == *want => None,
                    Ok(_) => Some(State::Stale { was: None }),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(State::Missing),
                    Err(e) => return Err(anyhow!("{}: {e}", file.display())),
                })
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
            Part::Skill { file } => {
                let Some(text) = &want.skill else { return Ok(false) };
                if std::fs::read_to_string(file).is_ok_and(|t| t == *text) {
                    return Ok(false);
                }
                let dir = file.parent().expect("a skill's folder");
                std::fs::create_dir_all(dir).map_err(|e| anyhow!("{}: {e}", dir.display()))?;
                rl_core::atomic::write(file, text.as_bytes()).map_err(|e| anyhow!("{}: {e}", file.display()))?;
                Ok(true)
            }
        }
    }

    /// Takes Relay's out: its hooks, its server. A setting stays: it is
    /// yours by then. Whether anything changed.
    pub fn remove(&self) -> Result<bool> {
        match self {
            Part::Hooks { hooks, file } => user_hooks::uninstall(file, hooks),
            Part::Mcp(m) => m.remove(),
            Part::Setting { .. } => Ok(false),
            // Only a file that is Relay's: one of yours by that name stays.
            Part::Skill { file } => {
                if !std::fs::read_to_string(file).is_ok_and(|t| is_ours(&t)) {
                    return Ok(false);
                }
                std::fs::remove_file(file).map_err(|e| anyhow!("{}: {e}", file.display()))?;
                if let Some(dir) = file.parent() {
                    let _ = std::fs::remove_dir(dir);
                }
                Ok(true)
            }
        }
    }

    /// The value a setting is set to, for words: `false`.
    pub fn value(&self) -> Option<String> {
        match self {
            Part::Setting { setting, .. } => Some(setting.value.to_string()),
            _ => None,
        }
    }
}

fn one(path: &Path, setting: &settings::Setting) -> settings::Place {
    settings::Place {
        path: path.to_path_buf(),
        set: vec![setting.clone()],
    }
}

/// The parts of the harness `name`: its `hooks` in their file, its MCP
/// `place`, Relay's skill in its `skills` folder, its `settings` key by
/// key — each in its file as `env` finds it.
/// An error where one's file is not known (`HOME` not set).
pub fn parts(
    name: &str,
    hooks: Option<&UserHooks>,
    mcp: Option<mcp_entry::Place>,
    settings: Option<&settings::Settings>,
    skills: Option<&crate::registry::Skills>,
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
    if let Some(s) = skills {
        let dir = s
            .dir(env)
            .ok_or_else(|| anyhow!("{name}: HOME is not set, so where its skills are is not known"))?;
        parts.push(Part::Skill {
            file: dir.join(SKILL).join("SKILL.md"),
        });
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
    Ok(parts)
}
