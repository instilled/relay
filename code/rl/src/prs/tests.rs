use super::*;

/// One pull request as GitHub answers it, on a branch of this repository.
fn node(number: u64, more: serde_json::Value) -> serde_json::Value {
    let mut n = serde_json::json!({
        "number": number,
        "url": format!("https://x/pull/{number}"),
        "isDraft": false,
        "isCrossRepository": false,
        "baseRefName": "main",
        "statusCheckRollup": {"state": "SUCCESS"},
    });
    n.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    n
}

/// What the pull requests of `branch` say of it.
fn picked(branch: &str, nodes: &[serde_json::Value]) -> Option<Shown> {
    let out = serde_json::json!({"data": {"repository": {"b0": {"nodes": nodes}}}});
    let mut said = read_open(out.to_string().as_bytes(), &[branch]).expect("an answer");
    said.remove(0).map(|p| p.shown)
}

#[test]
fn a_pull_request_is_read_with_how_it_and_its_build_stand() {
    let shown = |more| picked("feat", &[node(7, more)]).unwrap();
    let is = |state, build| Shown {
        number: 7,
        state: Some(state),
        build,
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
        r#"{"data": {"repository": {}}}"#,
    ] {
        assert_eq!(read_open(out.as_bytes(), &["feat"]), None, "{out}");
    }
}

#[test]
fn a_branch_name_is_never_part_of_the_query() {
    let odd = r#"x"){id}#@{owner}"#;
    let args = question(&["feat", odd]);
    assert!(args.contains(&format!("b1={odd}")), "{args:?}");
    let query = args.iter().find(|a| a.starts_with("query=")).unwrap();
    assert!(!query.contains(odd) && !query.contains("feat"), "{query}");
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
