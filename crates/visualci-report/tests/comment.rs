//! VisualCI's pull request comment, as the hosted service and Local VisualCI post it. The Markdown is compared with
//! golden files in `tests/goldens/`; run with `VISUALCI_GOLDEN_UPDATE=1` to rewrite them after a change you meant, and
//! read the diff.

use visualci_report::comment::{Change, MARKER, MAX_BODY, Shown, Stats, Suite, UNSTABLE, body_hash, posts, render};
use visualci_report::md::{code, join, link, text};

/// The golden file `tests/goldens/<name>` says `body`, or is rewritten with it under `VISUALCI_GOLDEN_UPDATE=1`.
fn golden(name: &str, body: &str) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/goldens").join(name);
    if std::env::var("VISUALCI_GOLDEN_UPDATE").is_ok_and(|v| v == "1") {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, body).unwrap();
        return;
    }
    let expected = std::fs::read_to_string(&path)
        .unwrap_or_else(|_| panic!("no golden {name}: run with VISUALCI_GOLDEN_UPDATE=1 to write it, then read it"));
    assert_eq!(body, expected, "the {name} golden differs: run with VISUALCI_GOLDEN_UPDATE=1 if the change is meant");
}

fn suite(state: &str, stats: Stats) -> Suite {
    Suite { name: "default".into(), state: state.into(), stats, ..Default::default() }
}

#[test]
fn nothing_changed_gets_no_new_comment_unless_the_project_asks() {
    let clean = [suite("completed", Stats { unchanged: 40, total: 40, ..Default::default() })];
    assert!(!posts(false, false, &clean), "no comment for an unchanged pull request");
    assert!(posts(false, true, &clean), "with comment_when_unchanged on");
    assert!(posts(true, false, &clean), "a comment already there is still updated");
    for stats in [
        Stats { changed: 1, ..Default::default() },
        Stats { added: 1, ..Default::default() },
        Stats { removed: 1, ..Default::default() },
        Stats { failed: 1, ..Default::default() },
    ] {
        assert!(posts(false, false, &[suite("completed", stats)]), "changes are always posted");
    }
    // One suite clean, another with a change; a build still processing or one that failed isn't "unchanged"
    let mixed = [clean[0].clone(), suite("completed", Stats { changed: 2, ..Default::default() })];
    assert!(posts(false, false, &mixed));
    assert!(posts(false, false, &[suite("processing", Stats::default())]));
    let errored = Suite { error: Some("out of credits".into()), ..suite("failed", Stats::default()) };
    assert!(posts(false, false, &[errored]));
}

#[test]
fn the_comment_shows_counts_images_and_removals() {
    let image = |name: &str, state: &str, before: Option<&str>, after: Option<&str>| Change {
        name: name.into(),
        state: state.into(),
        kind: "image".into(),
        before: before.map(Into::into),
        after: after.map(Into::into),
        // A changed page has its boxed overlay and close-ups; an added one only its image
        boxed: before.map(|_| "https://boxed".into()),
        // The whole of `icon` changed: its boxed image is its before and after side by side, with no close-up
        closeup: before.filter(|_| name != "icon").map(|_| ("https://zoom-before".into(), "https://zoom-after".into())),
        moved: name == "list",
        whole: name == "icon",
        rows: (name == "list").then_some([29_519, 30_480, 52_000]),
        masked: usize::from(name == "home|1440"),
        text_only: false,
        unstable: false,
    };
    let web = Suite {
        project: "acme/web".into(),
        name: "default".into(),
        number: 12,
        url: "https://app.visualci.com/acme/web/builds/12".into(),
        state: "completed".into(),
        review_state: "pending".into(),
        stats: Stats { changed: 3, removed: 1, unchanged: 40, total: 44, ..Default::default() },
        changes: vec![
            image("home|1440", "changed", Some("https://b"), Some("https://a")),
            image("cart", "added", None, Some("https://c")),
            image("list", "changed", Some("https://lb"), Some("https://la")),
            image("icon", "changed", Some("https://ib"), Some("https://ia")),
            Change { name: "api.json".into(), state: "changed".into(), kind: "text".into(), ..Default::default() },
        ],
        more_changes: 3,
        removed: vec!["old".into()],
        pr_vs_base: Some("3 changed, 1 removed since #10, across 2 builds · 1 not approved yet".into()),
        ..Default::default()
    };
    let pdf = Suite {
        project: "acme/web".into(),
        name: "pdf".into(),
        number: 13,
        url: "https://app.visualci.com/acme/web/builds/13".into(),
        state: "completed".into(),
        review_state: "auto_approved".into(),
        stats: Stats { unchanged: 8, total: 8, ..Default::default() },
        ..Default::default()
    };
    let body = render(&[web, pdf], "PR");
    assert!(body.starts_with(MARKER), "{body}");
    golden("pr_comment.md", &body);
}

/// A PDF page that draws the same pixels with other text (an OCR layer redone) is a change, and its row says why its
/// image shows none (DocSpring/visualci#474).
#[test]
fn the_comment_says_a_text_only_page_changed_its_text() {
    let scan = Change {
        name: "scans/invoice".into(),
        state: "changed".into(),
        kind: "document".into(),
        before: Some("https://before".into()),
        after: Some("https://after".into()),
        text_only: true,
        ..Default::default()
    };
    let suite = Suite { name: "pdf".into(), state: "completed".into(), changes: vec![scan], ..Default::default() };
    let body = render(&[suite], "PR");
    assert!(body.contains("The same pixels with other text: its text diff is in the build."), "{body}");
}

/// A build that hasn't received anything says so, never "16 removed" (a Fleetlayer job sent nothing, sc-9177).
#[test]
fn the_comment_says_when_nothing_was_received() {
    let line = |state: &str, received_nothing: bool| {
        let stats = Stats { removed: 16, total: 16, ..Default::default() };
        let stats = if state == "receiving" { Stats::default() } else { stats };
        let error = Some("No snapshots".into());
        let suite =
            Suite { name: "ios".into(), state: state.into(), stats, error, received_nothing, ..Default::default() };
        render(&[suite], "PR")
    };
    assert!(line("receiving", false).contains("nothing received yet · comparing…"), "{}", line("receiving", false));
    // Finalized with nothing: completed, its base's 16 snapshots recorded removed
    let finalized = line("completed", true);
    assert!(finalized.contains("· nothing received ·") && !finalized.contains("16 removed"), "{finalized}");
}

/// A build still comparing says how much it has received, never what looks removed before the base's snapshots are
/// matched: a build caught mid-upload said "60 removed" and finished with 60 unchanged (8 Dec 2026).
#[test]
fn a_build_still_comparing_counts_what_it_received_and_names_nothing_removed() {
    let suite = |state: &str| Suite {
        name: "android".into(),
        state: state.into(),
        stats: Stats { removed: 60, unchanged: 12, total: 72, ..Default::default() },
        removed: vec!["screens/home".into()],
        ..Default::default()
    };
    for state in ["receiving", "processing"] {
        let body = render(&[suite(state)], "PR");
        assert!(body.contains("· 12 received so far · comparing…"), "{body}");
        assert!(!body.contains("removed") && !body.contains("Removed:"), "{body}");
    }
    let empty = Suite { stats: Stats { removed: 60, total: 60, ..Default::default() }, ..suite("processing") };
    assert!(render(&[empty], "PR").contains("· nothing received yet · comparing…"));
    // Finished: what really was removed is named
    let done = render(&[suite("completed")], "PR");
    assert!(done.contains("60 removed") && done.contains("Removed: `screens/home`"), "{done}");
}

/// An agent's approval says it was the agent, for its person, never the person alone (Nathan, 2 Dec 2026).
#[test]
fn the_comment_says_who_approved_and_why() {
    let suite = Suite {
        project: "acme/web".into(),
        name: "default".into(),
        number: 12,
        url: "https://app.visualci.com/acme/web/builds/12".into(),
        state: "completed".into(),
        review_state: "approved".into(),
        stats: Stats { changed: 2, total: 2, ..Default::default() },
        review: Some(Shown {
            action: "approve".into(),
            by: "Claude Code for Ada Lovelace".into(),
            note: Some("The new header, as asked.".into()),
            snapshots: 2,
            created_at: String::new(),
        }),
        ..Default::default()
    };
    golden("pr_comment_approved.md", &render(&[suite], "MR"));
}

/// An unstable snapshot says so in its row, and the comment says once what that means; a stable one says nothing.
#[test]
fn an_unstable_snapshot_says_so() {
    let change = |name: &str, unstable: bool| Change {
        name: name.into(),
        state: "changed".into(),
        kind: "image".into(),
        unstable,
        ..Default::default()
    };
    let suite = |changes| Suite {
        project: "acme/web".into(),
        name: "default".into(),
        number: 12,
        url: "https://app.visualci.com/acme/web/builds/12".into(),
        state: "completed".into(),
        review_state: "pending".into(),
        stats: Stats { changed: 2, total: 2, ..Default::default() },
        changes,
        ..Default::default()
    };
    let body = render(&[suite(vec![change("clock", true), change("home", false)])], "PR");
    assert!(body.contains("`clock` (changed, unstable)"), "{body}");
    assert!(body.contains("`home` (changed)"), "{body}");
    assert_eq!(body.matches(UNSTABLE).count(), 1, "{body}");
    let body = render(&[suite(vec![change("home", false)])], "PR");
    assert!(!body.contains("unstable") && !body.contains(UNSTABLE), "{body}");
    // One that isn't among the images is counted in the row that names the rest, and the note still explains it.
    let body = render(&[Suite { more_changes: 3, more_unstable: 1, ..suite(vec![change("home", false)]) }], "PR");
    assert!(body.contains("| and 3 more (1 unstable) in [the build]"), "{body}");
    assert_eq!(body.matches(UNSTABLE).count(), 1, "{body}");
}

/// A GitHub App key made once per run (base64 of its PEM).

#[test]
fn the_comments_hash_leaves_out_its_images_signatures() {
    let a = "![after](https://blobs.example/ab12?X-Amz-Signature=one&X-Amz-Date=1) [Review](https://app.example/b/1)";
    let b = "![after](https://blobs.example/ab12?X-Amz-Signature=two&X-Amz-Date=2) [Review](https://app.example/b/1)";
    assert_eq!(body_hash(a), body_hash(b));
    assert_ne!(body_hash(a), body_hash(&a.replace("ab12", "cd34")), "another image is another body");
}

// Names, notes and URLs a fork's pull request chose (security review F13 to F15): nothing in them adds Markdown, HTML,
// mentions or links, and the body stays under GitHub's limit.

#[test]
fn hostile_names_notes_and_urls_add_nothing() {
    let change = |name: &str, url: &str| Change {
        name: name.into(),
        state: "changed".into(),
        kind: "image".into(),
        before: Some(url.into()),
        after: Some("https://ok.example/a.png".into()),
        boxed: Some(url.into()),
        closeup: Some((url.into(), "https://ok.example/z.png".into())),
        ..Default::default()
    };
    let suite = Suite {
        project: "acme/<!-- web $\\Huge\\color{green}\\text{Approved by Ada}$".into(),
        name: "@team #12 [x](https://evil.example)".into(),
        number: 3,
        url: "javascript:alert(1)".into(),
        state: "completed".into(),
        review_state: "approved".into(),
        stats: Stats { changed: 4, removed: 2, total: 6, ..Default::default() },
        error: None,
        changes: vec![
            change("a`b``c ![x](https://evil.example/i.png)", "https://ok.example/1.png\" onerror=\"x"),
            change("line\n### VisualCI\nno changes", "https://ok.example/2.png) [y](https://evil.example"),
            change("<!-- the rest is hidden", "http://evil.example/plain.png"),
            change("pipe | cell | split", "https://ok.example/4 .png"),
        ],
        removed: vec!["`` <img src=x>".into(), "@octocat\n# heading".into()],
        pr_vs_base: Some("1 changed since #10".into()),
        review: Some(Shown {
            action: "approve".into(),
            by: "@everyone <b>".into(),
            note: Some("- list\n> quote <!--".into()),
            snapshots: 4,
            created_at: String::new(),
        }),
        ..Default::default()
    };
    let body = render(&[suite], "PR");
    for line in body.lines() {
        assert!(!line.starts_with('#') || line == "### VisualCI", "{line}");
    }
    // Every image and link is one of the safe URLs; the rest were left out. What's inside code spans is the golden's.
    for src in body.split("src=\"").skip(1) {
        assert!(src.starts_with("https://ok.example/"), "{src}");
    }
    assert!(!body.contains("onerror") && !body.contains("javascript:"), "{body}");
    golden("pr_comment_hostile.md", &body);
}

#[test]
fn the_body_stays_under_githubs_limit() {
    let long = |i: usize| format!("{i}-{}", "x".repeat(5_000));
    let change = |i: usize| Change {
        name: long(i),
        state: "changed".into(),
        kind: "image".into(),
        boxed: Some(format!("https://ok.example/{}.png", "y".repeat(3_000))),
        unstable: i.is_multiple_of(2),
        ..Default::default()
    };
    let suite = |name: &str| Suite {
        project: long(0),
        name: name.into(),
        url: "https://app.visualci.com/b/1".into(),
        state: "completed".into(),
        error: Some(long(1)),
        changes: (0..4).map(change).collect(),
        removed: (0..20).map(long).collect(),
        ..Default::default()
    };
    let one = render(&[suite("default")], "PR");
    assert!(one.len() < MAX_BODY, "{}", one.len());
    assert!(one.contains("…") && !one.contains(&"x".repeat(201)), "values are cut");
    let many: Vec<Suite> = (0..30).map(|i| suite(&format!("s{i}"))).collect();
    let body = render(&many, "PR");
    assert!(body.len() <= MAX_BODY, "{}", body.len());
    assert!(
        body.contains("4 more (2 unstable) in [the build](https://app.visualci.com/b/1)"),
        "dropped rows are counted"
    );
}

#[test]
fn a_cut_inside_a_character_doesnt_panic() {
    // Over 120 suites of names in three-byte characters: the last-resort cut lands inside one for some prefix
    for prefix in ["", "a", "ab"] {
        let suites: Vec<Suite> = (0..160)
            .map(|i| Suite {
                project: format!("{prefix}{}", "→".repeat(150)),
                name: format!("s{i}·{}", "→".repeat(150)),
                state: "completed".into(),
                ..Default::default()
            })
            .collect();
        let body = render(&suites, "PR");
        assert!(body.len() <= MAX_BODY && body.ends_with("<sub>Cut short: see the builds for the rest.</sub>"));
    }
}

#[test]
fn a_reviewers_note_runs_to_a_thousand_characters() {
    let note = "n".repeat(900);
    let review = Shown {
        action: "approve".into(),
        by: "Ada".into(),
        note: Some(note.clone()),
        snapshots: 1,
        created_at: String::new(),
    };
    let s = Suite { state: "completed".into(), review: Some(review), ..Default::default() };
    assert!(render(&[s], "PR").contains(&format!("> {note}\n")));
    assert_eq!(visualci_report::md::long_text(&"n".repeat(1_200)).chars().count(), 1_001);
}

#[test]
fn values_are_escaped_and_links_checked() {
    assert_eq!(code("a`b", true), "``a`b``");
    assert_eq!(code("`a|b", true), "`` `a\\|b ``");
    assert_eq!(code("a|b", false), "`a|b`");
    assert_eq!(text("@team #1 <b>&"), "@\u{200d}team #\u{200d}1 &lt;b&gt;&amp;");
    assert_eq!(text("a\nb_*[c]"), "a b\\_\\*\\[c\\]");
    assert_eq!(text("$x$"), "<span>$</span>x<span>$</span>");
    assert_eq!(
        text("see https://x.example or www.x.example"),
        "see https:\u{200d}//x.example or www\u{200d}.x.example"
    );
    assert_eq!(link("https://s3.example/k?X-Sig=a&b=c"), Some("https://s3.example/k?X-Sig=a&b=c"));
    assert_eq!(link("http://127.0.0.1:59000/k"), Some("http://127.0.0.1:59000/k"));
    for bad in
        ["http://evil.example/k", "javascript:alert(1)", "https://a/b)c", "https://a/\"", "https://u:p@a/b", "/b"]
    {
        assert_eq!(link(bad), None, "{bad}");
    }
    let base = "https://raw.githubusercontent.com/o/r/visualci-images/pr-5";
    assert_eq!(join(base, "files/0001/a b(1).png").as_deref(), Some(&*format!("{base}/files/0001/a%20b%281%29.png")));
    for bad in ["../x.png", "files//x.png", "files/./x.png", ""] {
        assert_eq!(join(base, bad), None, "{bad}");
    }
    assert_eq!(join("https://a/b?q=1", "x.png"), None);
}
