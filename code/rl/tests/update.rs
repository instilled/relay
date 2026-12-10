//! An update, end to end but for the network: the release's own
//! `install.sh` fetched by curl from a stand-in releases folder
//! (`RELAY_RELEASE_URL`, a `file://` one) and run on the folder given, with
//! the release's tag.

use std::path::Path;

/// A stand-in `install.sh`: its arguments kept beside the folder it is to
/// install into.
const INSTALL: &str = "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$4/args\"\n";

#[test]
fn the_releases_own_install_sh_runs_on_the_folder_with_its_tag() {
    let tmp = tempfile::tempdir().unwrap();
    let tag = "2026.12141000-aaaaaaaaa";
    let rel = tmp.path().join("releases");
    std::fs::create_dir_all(rel.join("download").join(tag)).unwrap();
    std::fs::write(rel.join("download").join(tag).join("install.sh"), INSTALL).unwrap();
    let bin = tmp.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    // SAFETY: the only test in this binary; nothing else reads the
    // environment meanwhile.
    unsafe { std::env::set_var("RELAY_RELEASE_URL", format!("file://{}", rel.display())) };
    let scratch = tmp.path().join("scratch");
    rl::update::install(tag, &bin, &scratch).unwrap();
    let args = std::fs::read_to_string(bin.join("args")).unwrap();
    assert_eq!(args, format!("--version\n{tag}\n--bin-dir\n{}\n", bin.display()));
    assert!(!scratch.join("install.sh").exists(), "the script is not left behind");

    let err = rl::update::install("2026.12151000-bbbbbbbbb", &bin, &scratch).unwrap_err();
    assert!(format!("{err:#}").starts_with("curl file://"), "{err:#}");
    assert!(!Path::new(&bin).join("rl").exists());
}
