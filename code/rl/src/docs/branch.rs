//! The markdown a checkout's branch added or changed against the project's
//! default branch: what the picker lists `▤ on branch`, beside what `git
//! status` says changed. A spec the agent wrote and committed days ago is
//! clean to `git status`, yet it is the branch's, and likely the newest.
//!
//! The default branch is `origin/HEAD` where it is set, else the first of
//! `origin/main`, `origin/master`, `main`, `master` there is; none, or HEAD
//! on it itself, and the branch has no files of its own. The files are
//! `git diff --name-only --diff-filter=AM <base>...HEAD` (from where the two
//! met), asked once per (HEAD, base) a checkout has: the two are read with
//! `git rev-parse` and `git for-each-ref` each time, and the diff run again
//! only once one of them moved.
//!
//! Listing only: a file on the branch is never one to read (`docs::read`),
//! counts for no row's tag and wants no one.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{LazyLock, Mutex};

/// The default branch, best first, as `for-each-ref` names it.
const BASES: [&str; 5] = [
    "refs/remotes/origin/HEAD",
    "refs/remotes/origin/main",
    "refs/remotes/origin/master",
    "refs/heads/main",
    "refs/heads/master",
];

/// The list's: what the sweeps and the picker share.
pub static BRANCHES: LazyLock<Branches> = LazyLock::new(Branches::default);

#[derive(Debug, Clone)]
struct Kept {
    head: String,
    base: String,
    files: Vec<String>,
}

/// Each checkout's branch files, as last diffed, and by which tips.
#[derive(Debug, Default)]
pub struct Branches {
    kept: Mutex<HashMap<PathBuf, Kept>>,
    diffs: AtomicUsize,
}

fn git(root: &Path, args: &[&str]) -> Option<Vec<u8>> {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .arg("--no-optional-locks")
        .args(args)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    out.status.success().then_some(out.stdout)
}

/// The branch's short name from its ref.
fn short(r: &str) -> &str {
    r.strip_prefix("refs/remotes/origin/")
        .or_else(|| r.strip_prefix("refs/heads/"))
        .unwrap_or(r)
}

/// HEAD's commit and the default branch's, for the checkout at `root`;
/// none where there is no default branch or HEAD is on it.
pub fn tips(root: &Path) -> Option<(String, String)> {
    let head = git(root, &["rev-parse", "HEAD", "--symbolic-full-name", "HEAD"])?;
    let head = String::from_utf8_lossy(&head);
    let mut lines = head.lines();
    let (sha, name) = (lines.next()?.trim().to_string(), lines.next().unwrap_or("").trim());
    let mut args = vec!["for-each-ref", "--format=%(refname) %(symref) %(objectname)"];
    args.extend(BASES);
    let refs = git(root, &args)?;
    let refs = String::from_utf8_lossy(&refs);
    let found: Vec<(&str, &str, &str)> = refs
        .lines()
        .filter_map(|l| {
            let mut f = l.split(' ');
            Some((f.next()?, f.next()?, f.next()?))
        })
        .collect();
    let (refname, symref, base) = BASES
        .iter()
        .find_map(|b| found.iter().find(|(r, _, o)| r == b && !o.is_empty()))?;
    let default = short(if symref.is_empty() { refname } else { symref });
    let on_it = name.strip_prefix("refs/heads/") == Some(default);
    (!on_it && sha != *base).then(|| (sha, base.to_string()))
}

/// What the branch between `base` and `head` added or changed, markdown
/// only: paths under the checkout's root.
fn diff(root: &Path, head: &str, base: &str) -> Vec<String> {
    let range = format!("{base}...{head}");
    let out = git(
        root,
        &[
            "diff",
            "--name-only",
            "-z",
            "--no-renames",
            "--diff-filter=AM",
            &range,
            "--",
            ":(icase)*.md",
            ":(icase)*.markdown",
        ],
    )
    .unwrap_or_default();
    out.split(|b| *b == 0)
        .filter(|p| !p.is_empty())
        .map(|p| String::from_utf8_lossy(p).into_owned())
        .collect()
}

impl Branches {
    fn kept(&self) -> std::sync::MutexGuard<'_, HashMap<PathBuf, Kept>> {
        self.kept.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The markdown the branch of the checkout at `root` added or changed,
    /// under its root; and whether git was asked for the diff this time.
    pub fn files(&self, root: &Path) -> (Vec<String>, bool) {
        let Some((head, base)) = tips(root) else {
            self.kept().remove(root);
            return (Vec::new(), false);
        };
        if let Some(k) = self.kept().get(root).filter(|k| k.head == head && k.base == base) {
            return (k.files.clone(), false);
        }
        let files = diff(root, &head, &base);
        self.diffs.fetch_add(1, Ordering::Relaxed);
        self.kept().insert(
            root.to_path_buf(),
            Kept {
                head,
                base,
                files: files.clone(),
            },
        );
        (files, true)
    }

    /// How many diffs were run, all told.
    pub fn diffs(&self) -> usize {
        self.diffs.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git_in(dir: &Path, args: &[&str]) {
        let st = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(st.success(), "git {args:?}");
    }

    #[test]
    fn a_branch_lists_what_it_added_or_changed_once_per_head_and_none_on_the_default() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let main = root.join("main");
        std::fs::create_dir_all(main.join("docs")).unwrap();
        git_in(&main, &["init", "-q", "-b", "main"]);
        git_in(&main, &["config", "user.email", "t@example.com"]);
        git_in(&main, &["config", "user.name", "t"]);
        git_in(&main, &["config", "commit.gpgsign", "false"]);
        std::fs::write(main.join("README.md"), "x").unwrap();
        std::fs::write(main.join("docs/old.md"), "x").unwrap();
        std::fs::write(main.join("gone.md"), "x").unwrap();
        git_in(&main, &["add", "."]);
        git_in(&main, &["commit", "-q", "-m", "one"]);
        let wt = root.join("wt");
        git_in(&main, &["worktree", "add", "-q", "-b", "feat", wt.to_str().unwrap()]);
        let b = Branches::default();
        assert_eq!(b.files(&wt), (Vec::new(), false), "where main is: nothing, no diff");
        std::fs::write(wt.join("docs/spec.md"), "new").unwrap();
        std::fs::write(wt.join("docs/old.md"), "changed").unwrap();
        std::fs::write(wt.join("code.rs"), "no").unwrap();
        std::fs::remove_file(wt.join("gone.md")).unwrap();
        git_in(&wt, &["add", "-A"]);
        git_in(&wt, &["commit", "-q", "-m", "two"]);
        // On main meanwhile: not the branch's.
        std::fs::write(main.join("MAIN.md"), "x").unwrap();
        git_in(&main, &["add", "."]);
        git_in(&main, &["commit", "-q", "-m", "three"]);
        let (mut files, ran) = b.files(&wt);
        files.sort();
        assert_eq!((files, ran), (vec!["docs/old.md".into(), "docs/spec.md".into()], true));
        let n = b.diffs();
        assert_eq!(b.files(&wt).0.len(), 2);
        assert_eq!(b.diffs(), n, "HEAD unchanged: no second diff");
        // The main checkout is on the default branch: none.
        assert_eq!(b.files(&main), (Vec::new(), false));
        assert_eq!(b.diffs(), n);
        // origin/HEAD says which is the default, before a local main.
        git_in(&main, &["update-ref", "refs/remotes/origin/trunk", "HEAD~1"]);
        git_in(
            &main,
            &["symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/trunk"],
        );
        assert!(tips(&main).is_some(), "main is no longer the default");
        let (head, base) = tips(&wt).unwrap();
        assert_ne!(head, base);
    }
}
