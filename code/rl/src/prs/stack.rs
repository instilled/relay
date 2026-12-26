//! A stack: open pull requests of one repository, each going to the branch of
//! the one below. Worked out from their branches alone, so one made by hand,
//! by a tool or on GitHub is the same.

use super::{Build, Said, Shown};
use std::collections::BTreeSet;

/// The most of a stack that is followed.
const MOST: usize = 50;

/// One pull request of a stack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub branch: String,
    pub title: String,
    /// The branch it goes to.
    pub base: String,
    pub shown: Shown,
    /// What failed, or how much still runs.
    pub note: Option<String>,
    /// What draws it under the one it forks from (`├ `); empty in a stack
    /// that does not fork.
    pub tree: String,
}

/// The stack `branch`'s pull request is in, the lowest first and each above
/// the one it goes to; empty where it has none. And every branch met on the
/// way, those `said` nothing of yet among them: what to ask for the rest.
pub(super) fn around(branch: &str, said: &dyn Fn(&str) -> Option<Said>) -> (Vec<Entry>, BTreeSet<String>) {
    let mut met = BTreeSet::from([branch.to_string()]);
    // Down to the lowest. What has no open pull request of this repository's
    // own, or is the default branch, is what the stack stands on.
    let mut lowest = branch.to_string();
    while met.len() < MOST {
        let base = match said(&lowest) {
            Some(Said {
                open: Some(p),
                trunk: false,
                ..
            }) if !p.fork => p.base,
            _ => break,
        };
        let new = met.insert(base.clone());
        let on = said(&base).is_some_and(|s| !s.trunk && s.open.is_some_and(|p| !p.fork));
        if !new || !on {
            break;
        }
        lowest = base;
    }
    let mut up = Up {
        said,
        met,
        out: Vec::new(),
    };
    up.climb(&lowest, String::new(), "", false);
    (up.out, up.met)
}

struct Up<'a> {
    said: &'a dyn Fn(&str) -> Option<Said>,
    met: BTreeSet<String>,
    out: Vec<Entry>,
}

impl Up<'_> {
    /// `branch`'s pull request, then all that stands on it: drawn after
    /// `tree`, those above it after `under`.
    fn climb(&mut self, branch: &str, tree: String, under: &str, below_failed: bool) {
        self.met.insert(branch.to_string());
        let Some(said) = (self.said)(branch) else { return };
        let Some(p) = said.open else { return };
        let failed = below_failed || p.shown.build == Some(Build::Failed);
        self.out.push(Entry {
            branch: branch.to_string(),
            title: p.title,
            base: p.base,
            shown: Shown {
                below_failed,
                ..p.shown
            },
            note: p.note,
            tree,
        });
        if said.trunk || p.fork {
            return;
        }
        self.met.extend(said.above.iter().take(MOST).cloned());
        // Those there is something to draw of, in the order they were opened.
        let mut above: Vec<(u64, String)> = said
            .above
            .into_iter()
            .filter(|b| self.out.iter().all(|e| e.branch != *b))
            .filter_map(|b| {
                let p = (self.said)(&b)?.open?;
                (p.base == branch).then_some((p.shown.number, b))
            })
            .collect();
        above.sort();
        let last = above.len().saturating_sub(1);
        for (i, (_, b)) in above.iter().enumerate() {
            if self.out.len() >= MOST {
                return;
            }
            let (joint, side) = match (last, i) {
                (0, _) => ("", ""),
                (_, i) if i == last => ("└ ", "  "),
                _ => ("├ ", "│ "),
            };
            self.climb(b, format!("{under}{joint}"), &format!("{under}{side}"), failed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Open, State};
    use super::*;
    use std::collections::BTreeMap;

    /// A repository on `main` with these open pull requests, `(number, head,
    /// base, build)`; `b` titled `b's`.
    fn repo(prs: &[(u64, &str, &str, Build)]) -> BTreeMap<String, Said> {
        let above = |b: &str| prs.iter().filter(|p| p.2 == b).map(|p| p.1.to_string()).collect();
        let mut all: BTreeMap<String, Said> = prs
            .iter()
            .map(|&(number, head, base, build)| {
                let open = Open {
                    url: format!("https://x/pull/{number}"),
                    title: format!("{head}'s"),
                    base: base.into(),
                    fork: false,
                    shown: Shown {
                        state: Some(State::Open),
                        build: Some(build),
                        ..Shown::number(number)
                    },
                    note: None,
                };
                let said = Said {
                    open: Some(open),
                    above: above(head),
                    trunk: head == "main",
                    merged: vec![],
                };
                (head.to_string(), said)
            })
            .collect();
        all.entry("main".into()).or_insert(Said {
            open: None,
            above: above("main"),
            trunk: true,
            merged: vec![],
        });
        all
    }

    /// The stack around `branch`, a line each: `├ #3 ui` and `↓✗`.
    fn drawn(all: &BTreeMap<String, Said>, branch: &str) -> Vec<String> {
        around(branch, &|b| all.get(b).cloned())
            .0
            .iter()
            .map(|e| {
                let below = if e.shown.below_failed { " ↓✗" } else { "" };
                format!("{}#{} {}{below}", e.tree, e.shown.number, e.branch)
            })
            .collect()
    }

    use Build::{Failed, Passed, Running};

    #[test]
    fn a_stack_is_the_same_from_any_of_its_branches_and_stands_on_the_trunk() {
        let all = repo(&[
            (1, "model", "main", Passed),
            (2, "api", "model", Failed),
            (3, "ui", "api", Running),
            (9, "other", "main", Failed),
        ]);
        for from in ["model", "api", "ui"] {
            assert_eq!(drawn(&all, from), ["#1 model", "#2 api", "#3 ui ↓✗"], "{from}");
        }
        assert_eq!(drawn(&all, "other"), ["#9 other"], "one alone");
        assert!(drawn(&all, "main").is_empty(), "the trunk has none");
        assert!(drawn(&all, "nowhere").is_empty());
    }

    #[test]
    fn only_a_fork_is_indented_and_what_stands_on_a_side_stays_on_it() {
        let all = repo(&[
            (1, "model", "main", Passed),
            (5, "export", "model", Passed),
            (3, "ui", "model", Failed),
            (6, "emails", "ui", Passed),
        ]);
        assert_eq!(
            drawn(&all, "export"),
            ["#1 model", "├ #3 ui", "│ #6 emails ↓✗", "└ #5 export"]
        );
    }

    #[test]
    fn what_is_not_known_yet_is_met_so_that_it_is_asked() {
        let mut all = repo(&[
            (1, "model", "main", Passed),
            (2, "api", "model", Passed),
            (3, "ui", "api", Passed),
        ]);
        all.remove("model");
        all.remove("ui");
        let (stack, met) = around("api", &|b| all.get(b).cloned());
        assert_eq!(stack.len(), 1);
        assert_eq!(met.into_iter().collect::<Vec<_>>(), ["api", "model", "ui"]);
        let (none, met) = around("new", &|_| None);
        assert!(none.is_empty());
        assert_eq!(met.len(), 1);
    }

    #[test]
    fn a_trunk_with_a_pull_request_of_its_own_is_no_part_of_a_stack_nor_is_a_ring_endless() {
        let all = repo(&[(1, "main", "release", Passed), (2, "api", "main", Passed)]);
        assert_eq!(drawn(&all, "api"), ["#2 api"]);
        assert_eq!(drawn(&all, "main"), ["#1 main"]);
        let ring = repo(&[(1, "a", "b", Passed), (2, "b", "a", Passed)]);
        assert_eq!(drawn(&ring, "a").len(), 2);
    }
}
