use super::*;

fn git(dir: &Path, args: &[&str]) {
    let who = ["user.name=t", "user.email=t@t", "commit.gpgsign=false"];
    let st = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(who.iter().flat_map(|c| ["-c", c]))
        .args(args)
        .status()
        .unwrap();
    assert!(st.success(), "{args:?}");
}

fn commit(dir: &Path, file: &str) {
    std::fs::write(dir.join(file), file).unwrap();
    git(dir, &["add", file]);
    git(dir, &["commit", "-qm", file]);
}

fn tip(dir: &Path, what: &str) -> String {
    let out = git::ask(dir, &["rev-parse", what]).unwrap();
    String::from_utf8(out).unwrap().trim().to_string()
}

/// A repository on `main`, ignoring `.env` and `out/`, and a worktree of it
/// on `feat`, a commit ahead.
fn repo() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let (main, wt) = (root.join("app"), root.join("wt"));
    std::fs::create_dir(&main).unwrap();
    git(&main, &["init", "-q", "-b", "main"]);
    std::fs::write(main.join(".gitignore"), ".env\nout/\n").unwrap();
    commit(&main, "one");
    git(&main, &["add", "."]);
    git(&main, &["commit", "-qm", "ignores"]);
    git(&main, &["worktree", "add", "-q", "-b", "feat", wt.to_str().unwrap()]);
    commit(&wt, "two");
    (tmp, main, wt)
}

/// A merged pull request of each branch, with the commit it is on now.
fn merged(wt: &Path, all: &[(&str, u64)]) -> MergedBy {
    all.iter()
        .map(|(b, number)| {
            let commits = vec!["an earlier one".into(), tip(wt, b)];
            (
                b.to_string(),
                vec![Merged {
                    number: *number,
                    commits,
                }],
            )
        })
        .collect()
}

fn why(wt: &Path, by: &MergedBy) -> String {
    check(wt, by).unwrap_err()
}

#[test]
fn a_worktree_is_done_with_once_its_branchs_very_commits_are_merged() {
    let (_tmp, _, wt) = repo();
    assert_eq!(why(&wt, &MergedBy::new()), "feat is not merged");
    let by = merged(&wt, &[("feat", 7)]);
    assert_eq!(check(&wt, &by).unwrap().merged, [("feat".to_string(), 7)]);
    commit(&wt, "after the merge");
    assert_eq!(why(&wt, &by), "feat is not merged", "a commit the pull request has not");
}

#[test]
fn a_branch_the_default_one_has_needs_no_pull_request() {
    let (_tmp, main, wt) = repo();
    git(&main, &["merge", "-q", "--no-ff", "-m", "m", "feat"]);
    let ready = check(&wt, &MergedBy::new()).unwrap();
    assert_eq!(ready.merged, [], "and is not deleted");
}

#[test]
fn every_branch_worked_on_there_counts() {
    let (_tmp, main, wt) = repo();
    git(&wt, &["checkout", "-q", "-b", "next"]);
    commit(&wt, "three");
    git(&wt, &["checkout", "-q", "-b", "empty", "main"]);
    git(&wt, &["checkout", "-q", "next"]);
    assert_eq!(git::worked_on(&wt), ["next", "feat", "empty"]);
    assert_eq!(why(&wt, &merged(&wt, &[("next", 8)])), "feat is not merged");
    assert_eq!(why(&wt, &merged(&wt, &[("feat", 7)])), "next is not merged");
    let both = merged(&wt, &[("feat", 7), ("next", 8)]);
    assert_eq!(
        check(&wt, &both).unwrap().merged,
        [("next".to_string(), 8), ("feat".to_string(), 7)]
    );
    // One another worktree has now is that one's.
    let other = main.with_file_name("other");
    git(&main, &["worktree", "add", "-q", other.to_str().unwrap(), "feat"]);
    assert!(check(&wt, &merged(&wt, &[("next", 8)])).is_ok());
}

#[test]
fn what_would_be_lost_keeps_it_and_what_is_ignored_is_said() {
    let (_tmp, _, wt) = repo();
    let by = merged(&wt, &[("feat", 7)]);
    std::fs::create_dir(wt.join("out")).unwrap();
    for f in ["out/a", "out/b", ".env"] {
        std::fs::write(wt.join(f), "x").unwrap();
    }
    assert_eq!(check(&wt, &by).unwrap().ignored, [".env", "out/"]);
    std::fs::write(wt.join("new"), "x").unwrap();
    assert_eq!(why(&wt, &by), "new is not committed");
    std::fs::write(wt.join("two"), "changed").unwrap();
    assert_eq!(why(&wt, &by), "2 files are not committed");
    git(&wt, &["add", "."]);
    git(&wt, &["checkout", "-q", "--detach"]);
    git(&wt, &["commit", "-qm", "on no branch"]);
    assert_eq!(why(&wt, &by), "it is on a commit no branch has");
}

#[test]
fn removing_takes_the_merged_branches_and_nothing_else() {
    let (_tmp, main, wt) = repo();
    git(&wt, &["branch", "aside"]);
    let by = merged(&wt, &[("feat", 7)]);
    std::fs::write(wt.join("late"), "x").unwrap();
    assert!(remove(&main, &wt, &by).is_err() && wt.exists(), "looked at again");
    std::fs::remove_file(wt.join("late")).unwrap();
    remove(&main, &wt, &by).unwrap();
    assert!(!wt.exists());
    let left = git::ask(&main, &["for-each-ref", "--format=%(refname:short)", "refs/heads/"]).unwrap();
    assert_eq!(String::from_utf8(left).unwrap(), "aside\nmain\n");
}

#[test]
fn only_a_lock_of_an_ended_claude_is_let_go_of() {
    let (_tmp, main, wt) = repo();
    let by = merged(&wt, &[("feat", 7)]);
    let path = wt.to_str().unwrap();
    git(&main, &["worktree", "lock", "--reason", "mine", path]);
    assert!(remove(&main, &wt, &by).unwrap_err().contains("locked"));
    git(&main, &["worktree", "unlock", path]);
    let mut ended = Command::new("true").spawn().unwrap();
    ended.wait().unwrap();
    let reason = format!("claude session w-1 (pid {} start 26293)", ended.id());
    git(&main, &["worktree", "lock", "--reason", &reason, path]);
    remove(&main, &wt, &by).unwrap();
    assert!(!wt.exists());
    assert_eq!(claudes("claude session x (pid 12 start 3)\n"), Some(12));
    assert_eq!(claudes("claude's own"), None);
    assert_eq!(claudes("mine (pid 12)"), None);
}

#[test]
fn a_worktree_inside_another_is_not_its() {
    let (_tmp, main, wt) = repo();
    let by = merged(&wt, &[("feat", 7)]);
    // Ignored, so `git status` says nothing of it.
    let inner = wt.join("out/inner");
    git(
        &main,
        &["worktree", "add", "-q", "-b", "inner", inner.to_str().unwrap()],
    );
    let mut c = listen(&inner, false);
    let pids = |top: &Path| services(top).unwrap().iter().map(|s| s.pid).collect::<Vec<_>>();
    let (outer, its) = (pids(&wt), pids(&inner));
    c.kill().unwrap();
    c.wait().unwrap();
    assert_eq!((outer, its), (vec![], vec![c.id() as i32]));
    assert!(why(&wt, &by).starts_with("another worktree is inside it"));
    assert!(remove(&main, &wt, &by).is_err() && inner.exists());
}

/// Listens on a port in `dir` until it is told to stop, or, `deaf`, killed.
fn listen(dir: &Path, deaf: bool) -> std::process::Child {
    use std::io::Read;
    let script = format!(
        "use IO::Socket::INET; {} my $s = IO::Socket::INET->new(Listen => 1, LocalAddr => '127.0.0.1') or die; \
         $| = 1; print 'ready'; close STDOUT; sleep 60",
        if deaf { "$SIG{TERM} = 'IGNORE';" } else { "" }
    );
    let mut c = Command::new("perl")
        .args(["-e", &script])
        .current_dir(dir)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    c.stdout.take().unwrap().read_to_string(&mut String::new()).unwrap();
    c
}

#[test]
fn what_listens_from_the_worktree_is_stopped_once_agreed_to() {
    let (_tmp, main, wt) = repo();
    let deep = wt.join("web");
    std::fs::create_dir(&deep).unwrap();
    let (mut theirs, mut ours) = (listen(&main, false), listen(&deep, false));
    // Has its folder there, and listens on nothing: left alone.
    let mut idle = Command::new("sleep").arg("60").current_dir(&wt).spawn().unwrap();

    let found = services(&wt).unwrap();
    assert_eq!(found.iter().map(|s| s.pid).collect::<Vec<_>>(), [ours.id() as i32]);
    assert_eq!(found[0].ports.len(), 1);
    assert!(found[0].words().starts_with("perl"), "{}", found[0].words());
    assert!(stop(&wt, &[]).unwrap_err().contains("started there meanwhile"));
    assert!(ours.try_wait().unwrap().is_none(), "not stopped unasked");

    stop(&wt, &found).unwrap();
    ours.wait().unwrap();
    assert!(theirs.try_wait().unwrap().is_none(), "the main checkout's goes on");
    assert!(idle.try_wait().unwrap().is_none());

    let mut deaf = listen(&deep, true);
    let found = services(&wt).unwrap();
    assert!(stop(&wt, &found).unwrap_err().contains("is still running"));
    for c in [&mut theirs, &mut idle, &mut deaf] {
        c.kill().unwrap();
        c.wait().unwrap();
    }
}
