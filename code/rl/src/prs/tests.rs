use super::*;

/// One pull request as GitHub answers it, on a branch of this repository.
fn node(number: u64, more: serde_json::Value) -> serde_json::Value {
    let mut n = serde_json::json!({
        "number": number,
        "url": format!("https://x/pull/{number}"),
        "title": format!("the {number}th"),
        "isDraft": false,
        "isCrossRepository": false,
        "baseRefName": "main",
        "statusCheckRollup": {"state": "SUCCESS"},
    });
    n.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    n
}

/// What is read of `branch`, `from` it the pull requests and `onto` it.
fn read_one(branch: &str, from: &[serde_json::Value], onto: &[serde_json::Value]) -> Said {
    let out = serde_json::json!({"data": {"repository": {
        "defaultBranchRef": {"name": "main"},
        "from0": {"nodes": from},
        "onto0": {"nodes": onto},
        "was0": {"nodes": []},
    }}});
    read(out.to_string().as_bytes(), &[branch])
        .expect("an answer")
        .remove(0)
}

/// What the pull requests of `branch` say of it.
fn picked(branch: &str, nodes: &[serde_json::Value]) -> Option<Shown> {
    read_one(branch, nodes, &[]).open.map(|p| p.shown)
}

#[test]
fn a_pull_request_is_read_with_how_it_and_its_build_stand() {
    let shown = |more| picked("feat", &[node(7, more)]).unwrap();
    let is = |state, build| Shown {
        number: 7,
        state: Some(state),
        build,
        below_failed: false,
        clean: false,
    };
    use serde_json::json;
    assert_eq!(shown(json!({})), is(State::Open, Some(Build::Passed)));
    for (word, build) in [
        ("FAILURE", Build::Failed),
        ("ERROR", Build::Failed),
        ("PENDING", Build::Running),
        ("EXPECTED", Build::Running),
    ] {
        let said = shown(json!({"statusCheckRollup": {"state": word}}));
        assert_eq!(said, is(State::Open, Some(build)), "{word}");
    }
    let no_checks = json!({"isDraft": true, "statusCheckRollup": null});
    assert_eq!(shown(no_checks), is(State::Draft, None));
}

#[test]
fn a_branchs_own_pull_request_goes_before_a_forks_of_the_same_name() {
    let fork = |n, base: &str| node(n, serde_json::json!({"isCrossRepository": true, "baseRefName": base}));
    let number = |branch, nodes: &[_]| picked(branch, nodes).map(|s| s.number);
    assert_eq!(number("feat", &[]), None);
    assert_eq!(
        number("feat", &[fork(9, "main"), node(7, serde_json::json!({}))]),
        Some(7)
    );
    assert_eq!(
        number("feat", &[fork(9, "main")]),
        Some(9),
        "one checked out from a fork"
    );
    assert_eq!(
        number("main", &[fork(9, "main")]),
        None,
        "a fork's main is not this main"
    );
}

#[test]
fn what_is_no_answer_is_none() {
    for out in [
        "",
        "not json",
        r#"{"data": {"repository": null}, "errors": [{"message": "no such repository"}]}"#,
        r#"{"data": {"repository": {"defaultBranchRef": null}}}"#,
    ] {
        assert_eq!(read(out.as_bytes(), &["feat"]), None, "{out}");
    }
}

#[test]
fn a_branch_name_is_never_part_of_the_query() {
    let odd = r#"x"){id}#@{owner}"#;
    let args = question(&["feat", odd]);
    assert!(args.contains(&format!("b1={odd}")), "{args:?}");
    let query = args.iter().find(|a| a.starts_with("query=")).unwrap();
    assert!(!query.contains(odd) && !query.contains("\"feat"), "{query}");
    // `-f`: `gh` takes it as it is; `-F` would read a file for an `@`.
    let at = args.iter().position(|a| a.starts_with("b1=")).unwrap();
    assert_eq!(args[at - 1], "-f");
}

#[test]
fn a_branch_is_asked_again_sooner_while_it_builds_and_at_once_when_pushed() {
    let ago = |s: u64| Some(SystemTime::now() - Duration::from_secs(s));
    let secs = Duration::from_secs;
    assert!(!is_due(secs(299), false, None));
    assert!(is_due(secs(300), false, None));
    assert!(!is_due(secs(29), true, None), "a build is watched");
    assert!(is_due(secs(30), true, None));
    assert!(is_due(secs(10), false, ago(5)), "pushed since it was asked");
    assert!(!is_due(secs(10), false, ago(20)), "asked since the push");
    assert!(is_due(secs(30), false, ago(60)), "its build may just be starting");
    assert!(!is_due(secs(30), false, ago(3600)), "an old push changes nothing");
    let ahead = Some(SystemTime::now() + secs(3600));
    assert!(!is_due(secs(30), false, ahead), "nor a clock gone wrong");
}

#[test]
fn what_failed_or_still_runs_is_said_of_a_build() {
    use serde_json::json;
    let run = |name: &str, status: &str, end: Option<&str>| json!({"name": name, "status": status, "conclusion": end});
    let note = |state: &str, checks: &[serde_json::Value]| {
        let rollup = json!({"state": state, "contexts": {"totalCount": checks.len(), "nodes": checks}});
        let from = node(7, json!({"statusCheckRollup": rollup}));
        read_one("feat", &[from], &[]).open.unwrap().note
    };
    let passed = run("lint", "COMPLETED", Some("SUCCESS"));
    let failed = run("test (ubuntu)", "COMPLETED", Some("FAILURE"));
    let running = run("test (macos)", "IN_PROGRESS", None);
    let status = |state: &str| json!({"context": "vercel", "state": state});
    let is = |s: &str| Some(s.to_string());
    assert_eq!(note("SUCCESS", std::slice::from_ref(&passed)), None);
    assert_eq!(
        note("FAILURE", &[passed.clone(), failed.clone()]),
        is("test (ubuntu) failed")
    );
    // A check run again under the same name is one check.
    assert_eq!(
        note("FAILURE", &[failed.clone(), failed, status("ERROR"), running.clone()]),
        is("test (ubuntu) failed +1")
    );
    assert_eq!(
        note("PENDING", &[passed, running, status("PENDING"), status("SUCCESS")]),
        is("2 of 4 checks running")
    );
}

#[test]
fn what_goes_to_a_branch_is_read_but_for_the_forks() {
    let onto = |head: &str, fork| serde_json::json!({"headRefName": head, "isCrossRepository": fork});
    let said = read_one("feat", &[], &[onto("api", false), onto("theirs", true)]);
    assert_eq!((said.above, said.trunk), (vec!["api".to_string()], false));
    assert!(read_one("main", &[], &[]).trunk);
}

#[test]
fn what_is_merged_from_a_branch_is_read_with_its_commits() {
    let out = serde_json::json!({"data": {"repository": {
        "defaultBranchRef": {"name": "main"},
        "from0": {"nodes": []},
        "onto0": {"nodes": []},
        "was0": {"nodes": [{"number": 7, "commits": {"nodes": [{"commit": {"oid": "a1"}}, {"commit": {"oid": "b2"}}]}}]},
    }}});
    let said = read(out.to_string().as_bytes(), &["feat"]).unwrap().remove(0);
    let commits = vec!["a1".to_string(), "b2".into()];
    assert_eq!(said.merged, [Merged { number: 7, commits }]);
}
