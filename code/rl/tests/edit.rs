//! `rl edit` with anything but one harness prompt: your own editor, every
//! argument passed through as it came, its exit status `rl edit`'s.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

/// A stand-in editor that writes each argument it got on a line of `argv`,
/// and exits 3.
fn editor(dir: &Path) -> (PathBuf, PathBuf) {
    let argv = dir.join("argv");
    let script = dir.join("my editor.sh");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\nfor a in \"$@\"; do printf '%s\\n' \"$a\"; done > '{}'\nexit 3\n",
            argv.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    (script, argv)
}

/// `rl edit <args>` with `RL_EDITOR` the stand-in: what it was given, and
/// `rl edit`'s exit code.
fn edit(args: &[&str]) -> (Vec<String>, Option<i32>) {
    let tmp = tempfile::tempdir().unwrap();
    let (script, argv) = editor(tmp.path());
    let quoted = format!("'{}'", script.display());
    let out = Command::new(env!("CARGO_BIN_EXE_rl"))
        .arg("edit")
        .args(args)
        .current_dir(tmp.path())
        .env("HOME", tmp.path())
        .env("RELAY_HOME", tmp.path().join(".relay"))
        .env("RL_EDITOR", quoted)
        .env_remove("RL_SESSION")
        .output()
        .unwrap();
    let got = std::fs::read_to_string(argv).unwrap_or_default();
    (got.lines().map(str::to_string).collect(), out.status.code())
}

#[test]
fn a_line_number_and_a_file_reach_your_editor() {
    assert_eq!(
        edit(&["+12", "notes.md"]),
        (vec!["+12".into(), "notes.md".into()], Some(3))
    );
}

#[test]
fn two_files_reach_your_editor() {
    assert_eq!(
        edit(&["a.md", "b c.md"]),
        (vec!["a.md".into(), "b c.md".into()], Some(3))
    );
}

#[test]
fn a_flag_reaches_your_editor() {
    assert_eq!(edit(&["-x", "a.md"]), (vec!["-x".into(), "a.md".into()], Some(3)));
}

#[test]
fn one_file_that_is_no_prompt_reaches_your_editor() {
    assert_eq!(edit(&["notes.md"]), (vec!["notes.md".into()], Some(3)));
}
