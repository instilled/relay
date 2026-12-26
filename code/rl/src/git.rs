//! A folder's git checkout as it stands, read from the files under `.git` —
//! no `git` to start, so the list can ask on every refresh.

use crate::badges::Badges;
use crate::prs;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// A folder's git checkout as it stands now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checkout {
    pub path: PathBuf,
    /// The branch checked out; none on a detached HEAD.
    pub branch: Option<String>,
    /// The commit, short, when HEAD is detached.
    pub detached: Option<String>,
    /// Linked worktrees, counted on the main checkout only.
    pub worktrees: usize,
    /// How many of those are done with (`Look::clean`), for `/clean`.
    pub done: usize,
    /// Its branch's open pull request, once `gh` said (`Prs::look`).
    pub pr: Option<prs::Shown>,
    /// What the configured badge commands said of it, in their order.
    pub badges: Vec<String>,
}

impl Checkout {
    /// What HEAD is, in a word: the branch, or the detached commit.
    pub fn head(&self) -> &str {
        self.branch.as_deref().or(self.detached.as_deref()).unwrap_or("")
    }
}

/// The checkouts of some folders, by folder.
pub type Checkouts = BTreeMap<PathBuf, Checkout>;

/// The folder at or above `dir` that holds a `.git` — a directory, or the
/// file a linked worktree has — so a worktree is a root of its own. One at
/// `$HOME` itself is a dotfiles repo, not a project's: passed over.
pub fn toplevel(dir: &Path) -> Option<PathBuf> {
    let home = std::env::var_os("HOME").filter(|h| !h.is_empty()).map(PathBuf::from);
    toplevel_under(dir, home.as_deref())
}

fn toplevel_under(dir: &Path, home: Option<&Path>) -> Option<PathBuf> {
    dir.ancestors()
        .find(|d| Some(*d) != home && d.join(".git").exists())
        .map(Path::to_path_buf)
}

/// The project a folder belongs to: its `toplevel`, except that a linked
/// worktree belongs to its main checkout.
pub fn project(dir: &Path) -> Option<PathBuf> {
    let top = toplevel(dir)?;
    Some(main_of(&top).unwrap_or(top))
}

/// The linked worktree `dir` is in, if it is in one: a session there works
/// in a copy of the project's files of its own, which no session in another
/// checkout writes to.
pub fn own_checkout(dir: &Path) -> Option<PathBuf> {
    let top = toplevel(dir)?;
    (main_of(&top).is_some_and(|m| m != top) && top.is_dir()).then_some(top)
}

/// The main checkout of the linked worktree at `top`: its `.git` file names
/// its entry under the main `.git/worktrees/` (`gitdir:`, relative to the
/// worktree), whose `commondir` names the common `.git` (relative to the
/// entry). The project is that folder's parent where it is a checkout's
/// `.git`, or a hidden folder in the project's (`app/.bare`); a bare
/// repository's (`~/code/app.git`) is the project itself, so the bare repos
/// of one folder are not one project. None for anything else — a `.git`
/// folder, or a submodule's file, whose entry has no `commondir`.
fn main_of(top: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(top.join(".git")).ok()?;
    let entry = clean(&top.join(text.trim().strip_prefix("gitdir:")?.trim()));
    let common = std::fs::read_to_string(entry.join("commondir")).ok()?;
    let common = clean(&entry.join(common.trim()));
    if !common.is_dir() {
        return None;
    }
    let in_project = common.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.'));
    if in_project {
        common.parent().map(Path::to_path_buf)
    } else {
        Some(common)
    }
}

/// A path with its `.` and `..` worked out by name, links left as they are,
/// so a project reads the way its folders were named.
fn clean(p: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    out
}

/// The git folder of the checkout `dir` is in, and whether that is a main one:
/// a linked worktree's `.git` is a file naming its entry.
fn gitdir(dir: &Path) -> Option<(PathBuf, bool)> {
    let dot = toplevel(dir)?.join(".git");
    if dot.is_dir() {
        return Some((dot, true));
    }
    let text = std::fs::read_to_string(&dot).ok()?;
    let to = text.trim().strip_prefix("gitdir:")?.trim();
    Some((dot.parent()?.join(to), false))
}

/// The folder a checkout's git folder shares with the repository's others:
/// itself, for a main one.
fn common(gitdir: PathBuf) -> PathBuf {
    match std::fs::read_to_string(gitdir.join("commondir")) {
        Ok(to) => gitdir.join(to.trim()),
        Err(_) => gitdir,
    }
}

/// What `git` prints for `args` in the checkout at `root`, taking no lock an
/// agent's own git may want; none where it fails.
pub fn ask(root: &Path, args: &[&str]) -> Option<Vec<u8>> {
    let out = std::process::Command::new("git")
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

/// The branches worked on in the checkout `dir` is in: the one there now
/// first, then every other its own HEAD's log says was. Some may be gone.
pub fn worked_on(dir: &Path) -> Vec<String> {
    let mut all: Vec<String> = checkout(dir).and_then(|c| c.branch).into_iter().collect();
    let log = gitdir(dir)
        .and_then(|(g, _)| std::fs::read(g.join("logs/HEAD")).ok())
        .unwrap_or_default();
    for line in String::from_utf8_lossy(&log).lines() {
        let Some((from, to)) = line
            .split_once("\tcheckout: moving from ")
            .and_then(|(_, m)| m.split_once(" to "))
        else {
            continue;
        };
        for b in [from, to] {
            let commit = b.len() >= 40 && b.bytes().all(|c| c.is_ascii_hexdigit());
            if !commit && !all.iter().any(|a| a == b) {
                all.push(b.into());
            }
        }
    }
    all
}

/// Why the linked worktree at `top` is locked; none where it is not.
pub fn lock(top: &Path) -> Option<String> {
    std::fs::read_to_string(gitdir(top)?.0.join("locked")).ok()
}

/// When `branch` of the repository `dir` is in last went to, or came from,
/// `origin`: when git last wrote its remote-tracking ref. None where it has
/// none, or git has packed it, which it does to refs long unchanged.
pub fn pushed(dir: &Path, branch: &str) -> Option<SystemTime> {
    let (gitdir, _) = gitdir(dir)?;
    let file = common(gitdir).join("refs/remotes/origin").join(branch);
    std::fs::metadata(file).ok()?.modified().ok()
}

/// A folder's checkout as it stands, read from the files under `.git`.
/// `None` outside a repo. The folder or any above it may hold the `.git`; a
/// linked worktree's is a file naming its real one. Linked worktrees are
/// counted on the main checkout only, and one whose folder is gone does not
/// count.
pub fn checkout(dir: &Path) -> Option<Checkout> {
    let (gitdir, main) = gitdir(dir)?;
    let head = std::fs::read_to_string(gitdir.join("HEAD")).ok()?;
    let head = head.trim();
    let (branch, detached) = match head.strip_prefix("ref:") {
        Some(r) => {
            let r = r.trim();
            (Some(r.strip_prefix("refs/heads/").unwrap_or(r).to_string()), None)
        }
        None => (None, Some(head.chars().take(7).collect())),
    };
    let worktrees = if main { linked(&gitdir).len() } else { 0 };
    Some(Checkout {
        path: dir.to_path_buf(),
        branch,
        detached,
        worktrees,
        done: 0,
        pr: None,
        badges: Vec::new(),
    })
}

/// The linked worktrees of the repository `dir` is in.
pub fn worktrees(dir: &Path) -> Vec<PathBuf> {
    gitdir(dir).map(|(g, _)| linked(&common(g))).unwrap_or_default()
}

/// The linked worktrees a repository knows of whose folders are still there.
fn linked(gitdir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(gitdir.join("worktrees")) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|e| {
            // `gitdir` in the entry names the worktree's own `.git` file.
            let dot = std::fs::read_to_string(e.path().join("gitdir")).ok()?;
            let dot = clean(&e.path().join(dot.trim()));
            dot.exists().then(|| dot.parent().map(Path::to_path_buf))?
        })
        .collect()
}

/// The checkouts of these folders, each with what the badge `commands` last
/// said of it (and the asking started again when due; see `Badges`). Folders
/// outside a repo are left out.
pub fn checkouts(folders: &[PathBuf], badges: &Badges, commands: &[String]) -> Checkouts {
    folders
        .iter()
        .filter_map(|f| {
            let mut c = checkout(f)?;
            c.badges = badges.of(&c, commands);
            Some((f.clone(), c))
        })
        .collect()
}

/// A checkout in words, for a header: `⎇ main`, its badges, `3 worktrees` —
/// the count on the main checkout only and only when there are any, and how
/// many of them `/clean` can take.
pub fn checkout_words(c: &Checkout) -> Vec<String> {
    let mut words = vec![format!("⎇ {}", c.head())];
    words.extend(c.badges.iter().cloned());
    match c.worktrees {
        0 => {}
        1 => words.push("1 worktree".into()),
        n => words.push(format!("{n} worktrees")),
    }
    if c.done > 0 {
        words.push(format!("{} merged /clean", c.done));
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(dir: &Path, args: &[&str]) {
        let st = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .status()
            .unwrap();
        assert!(st.success());
    }

    #[test]
    fn a_checkout_is_read_from_its_files() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let repo = root.join("repo");
        std::fs::create_dir_all(repo.join("deep")).unwrap();
        assert_eq!(checkout(&repo), None);

        git(&repo, &["init", "-q", "-b", "trunk"]);
        let c = checkout(&repo).unwrap();
        assert_eq!((c.branch.as_deref(), c.detached, c.worktrees), (Some("trunk"), None, 0));
        // A folder inside the repo reads the same HEAD.
        assert_eq!(checkout(&repo.join("deep")).unwrap().head(), "trunk");

        git(
            &repo,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                "one",
            ],
        );
        git(
            &repo,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "feat",
                root.join("wt1").to_str().unwrap(),
            ],
        );
        git(
            &repo,
            &["worktree", "add", "-q", "-b", "fix", root.join("wt2").to_str().unwrap()],
        );
        assert_eq!(checkout(&repo).unwrap().worktrees, 2);
        // A linked worktree has its own branch and no count.
        let wt = checkout(&root.join("wt1")).unwrap();
        assert_eq!((wt.head(), wt.worktrees), ("feat", 0));
        // One whose folder is gone no longer counts.
        std::fs::remove_dir_all(root.join("wt2")).unwrap();
        assert_eq!(checkout(&repo).unwrap().worktrees, 1);

        git(&repo, &["checkout", "-q", "--detach"]);
        let c = checkout(&repo).unwrap();
        assert_eq!(c.branch, None);
        assert_eq!(c.detached.as_deref().map(str::len), Some(7));
        assert_eq!(c.head(), c.detached.as_deref().unwrap());
    }

    #[test]
    fn a_push_is_seen_from_the_main_checkout_and_a_worktree() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let (repo, bare, wt) = (root.join("repo"), root.join("up.git"), root.join("wt"));
        std::fs::create_dir_all(&repo).unwrap();
        git(&root, &["init", "-q", "--bare", bare.to_str().unwrap()]);
        git(&repo, &["init", "-q", "-b", "trunk"]);
        let who = ["-c", "user.name=t", "-c", "user.email=t@t"];
        git(
            &repo,
            &[&who[..], &["commit", "-q", "--allow-empty", "-m", "one"]].concat(),
        );
        git(&repo, &["remote", "add", "origin", bare.to_str().unwrap()]);
        git(&repo, &["worktree", "add", "-q", "-b", "a/feat", wt.to_str().unwrap()]);
        assert_eq!(pushed(&wt, "a/feat"), None, "not pushed yet");
        git(&wt, &["push", "-q", "origin", "a/feat"]);
        assert!(pushed(&wt, "a/feat").is_some());
        assert_eq!(pushed(&wt, "a/feat"), pushed(&repo, "a/feat"));
        assert_eq!(pushed(&repo, "trunk"), None);
    }

    #[test]
    fn a_worktree_belongs_to_its_main_checkout_and_a_submodule_stands_alone() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        // The main checkout, and a linked worktree inside it, as git lays
        // them out: `.git/worktrees/foo/{gitdir,commondir}` and the
        // worktree's `.git` file pointing there.
        let main = root.join("relay");
        let entry = main.join(".git/worktrees/foo");
        std::fs::create_dir_all(&entry).unwrap();
        let wt = main.join(".claude/worktrees/foo");
        std::fs::create_dir_all(wt.join("src")).unwrap();
        std::fs::write(wt.join(".git"), format!("gitdir: {}\n", entry.display())).unwrap();
        std::fs::write(entry.join("gitdir"), format!("{}\n", wt.join(".git").display())).unwrap();
        std::fs::write(entry.join("commondir"), "../..\n").unwrap();
        assert_eq!(project(&wt.join("src")), Some(main.clone()));
        assert_eq!(project(&wt), Some(main.clone()));
        assert_eq!(project(&main), Some(main.clone()));
        // A relative `gitdir:` is the worktree's own.
        let wt2 = root.join("elsewhere/bar");
        let entry2 = main.join(".git/worktrees/bar");
        std::fs::create_dir_all(&entry2).unwrap();
        std::fs::create_dir_all(&wt2).unwrap();
        std::fs::write(wt2.join(".git"), "gitdir: ../../relay/.git/worktrees/bar\n").unwrap();
        std::fs::write(entry2.join("commondir"), "../..\n").unwrap();
        assert_eq!(project(&wt2), Some(main.clone()));
        // A submodule's `.git` points into its parent's `.git/modules`, with
        // no `commondir`: a project of its own.
        let sub = main.join("vendor/lib");
        let module = main.join(".git/modules/lib");
        std::fs::create_dir_all(&module).unwrap();
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(sub.join(".git"), "gitdir: ../../.git/modules/lib\n").unwrap();
        assert_eq!(project(&sub), Some(sub.clone()));
        // A `.git` file that names nothing there is its own folder's.
        let odd = root.join("odd");
        std::fs::create_dir_all(&odd).unwrap();
        std::fs::write(odd.join(".git"), "gitdir: /nowhere\n").unwrap();
        assert_eq!(project(&odd), Some(odd.clone()));
        assert_eq!(project(&root.join("none")), None);
    }

    #[test]
    fn a_bare_repository_is_the_project_of_its_worktrees() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let commit = |dir: &Path| {
            git(
                dir,
                &[
                    "-c",
                    "user.name=t",
                    "-c",
                    "user.email=t@t",
                    "commit",
                    "-q",
                    "--allow-empty",
                    "-m",
                    "one",
                ],
            )
        };
        // Two bare repos side by side, each with a worktree beside it.
        let mut projects = Vec::new();
        for name in ["app", "web"] {
            let seed = root.join(format!("{name}-seed"));
            std::fs::create_dir_all(&seed).unwrap();
            git(&seed, &["init", "-q", "-b", "trunk"]);
            commit(&seed);
            let bare = root.join(format!("{name}.git"));
            git(
                &root,
                &["clone", "-q", "--bare", seed.to_str().unwrap(), bare.to_str().unwrap()],
            );
            let wt = root.join(name);
            git(&bare, &["worktree", "add", "-q", "-b", "feat", wt.to_str().unwrap()]);
            assert_eq!(project(&wt), Some(bare.clone()));
            assert_eq!(own_checkout(&wt), Some(wt.clone()));
            projects.push(project(&wt));
        }
        assert_ne!(projects[0], projects[1], "two bare repos are two projects");
        // A bare repo kept hidden in the project's folder (`app/.bare`): the
        // project is that folder.
        let proj = root.join("tool");
        std::fs::create_dir_all(&proj).unwrap();
        let bare = proj.join(".bare");
        git(
            &root,
            &[
                "clone",
                "-q",
                "--bare",
                root.join("app.git").to_str().unwrap(),
                bare.to_str().unwrap(),
            ],
        );
        let wt = proj.join("main");
        git(&bare, &["worktree", "add", "-q", "-b", "x", wt.to_str().unwrap()]);
        assert_eq!(project(&wt), Some(proj));
    }

    #[test]
    fn the_toplevel_is_the_nearest_folder_with_a_dot_git_file_or_directory() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let repo = root.join("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::create_dir_all(repo.join("a/b")).unwrap();
        assert_eq!(toplevel(&repo.join("a/b")), Some(repo.clone()));
        assert_eq!(toplevel(&repo), Some(repo.clone()));
        // A linked worktree's `.git` is a file; its folder is a root too.
        let wt = repo.join("a/wt");
        std::fs::create_dir_all(&wt).unwrap();
        std::fs::write(wt.join(".git"), "gitdir: /elsewhere\n").unwrap();
        assert_eq!(toplevel(&wt), Some(wt));
        assert_eq!(toplevel(&root.join("nowhere")), None);
        // A dotfiles repo at home is no project's root.
        let home = root.join("home");
        std::fs::create_dir_all(home.join(".git")).unwrap();
        std::fs::create_dir_all(home.join("src/x")).unwrap();
        assert_eq!(toplevel_under(&home.join("src/x"), Some(&home)), None);
        assert_eq!(toplevel_under(&home, Some(&home)), None);
        assert_eq!(toplevel_under(&home.join("src/x"), None), Some(home.clone()));
        std::fs::create_dir_all(home.join("src/.git")).unwrap();
        assert_eq!(toplevel_under(&home.join("src/x"), Some(&home)), Some(home.join("src")));
    }

    #[test]
    fn a_checkout_in_words() {
        let co = |branch: Option<&str>, worktrees, badges: &[&str]| Checkout {
            path: "/w".into(),
            branch: branch.map(Into::into),
            detached: branch.is_none().then(|| "abc1234".to_string()),
            worktrees,
            done: 0,
            pr: None,
            badges: badges.iter().map(|b| b.to_string()).collect(),
        };
        assert_eq!(checkout_words(&co(Some("main"), 0, &[])), ["⎇ main"]);
        assert_eq!(checkout_words(&co(Some("main"), 1, &[])), ["⎇ main", "1 worktree"]);
        assert_eq!(
            checkout_words(&co(Some("main"), 2, &["v1.2"])),
            ["⎇ main", "v1.2", "2 worktrees"]
        );
        assert_eq!(checkout_words(&co(None, 0, &[])), ["⎇ abc1234"]);
    }
}
