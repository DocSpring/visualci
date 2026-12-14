use super::*;

fn list(p: &[&str]) -> Vec<String> {
    p.iter().map(ToString::to_string).collect()
}

#[test]
fn trusted_refs_are_branches_or_branch_prefixes() {
    assert_eq!(trusted_patterns(&list(&["main", " release/* ", "main"])), Ok(list(&["main", "release/*"])));
    for bad in ["*", "", "refs/heads/main", "re*lease", "a b", "x..y", "/main", "feat^", "a:b", "a?", "a[b"] {
        assert!(trusted_patterns(&list(&[bad])).is_err(), "{bad:?}");
    }
    let many: Vec<String> = (0..=MAX_TRUSTED_REFS).map(|i| format!("b{i}")).collect();
    assert!(trusted_patterns(&many).is_err());
}

#[test]
fn a_purge_by_job_or_prefix_names_its_repository() {
    let ok = |p: Purge| p.checked().is_ok();
    assert!(ok(Purge::default()));
    assert!(ok(Purge { repository_id: Some(1), ..Purge::default() }));
    assert!(ok(Purge { repository_id: Some(1), job: Some("test-linux_x64".into()), ..Purge::default() }));
    assert!(ok(Purge { repository_id: Some(1), prefix: Some("cigen/1/0/test/".into()), ..Purge::default() }));
    // A job or a prefix alone would reach every repository
    assert!(!ok(Purge { job: Some("test".into()), ..Purge::default() }));
    assert!(!ok(Purge { prefix: Some("cigen/1/".into()), ..Purge::default() }));
    assert!(!ok(Purge { repository_id: Some(1), job: Some("a b".into()), ..Purge::default() }));
    assert!(!ok(Purge { repository_id: Some(1), prefix: Some("other/".into()), ..Purge::default() }));
    let both = Purge { repository_id: Some(1), job: Some("test".into()), prefix: Some("cigen/".into()) };
    assert!(!ok(both));
}
