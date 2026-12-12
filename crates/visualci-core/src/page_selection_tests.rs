use super::*;

fn picked(spec: &str, count: usize) -> Vec<usize> {
    let p: Pages = spec.parse().unwrap();
    (0..count).filter(|&i| p.selects(i, count)).map(|i| i + 1).collect()
}

#[test]
fn ranges_and_last_pick_pages_counted_from_one() {
    assert_eq!(picked("1-3,last", 200), vec![1, 2, 3, 200]);
    assert_eq!(picked("2, 5-6", 10), vec![2, 5, 6]);
    assert_eq!(picked("last", 7), vec![7]);
    assert_eq!(picked("all", 3), vec![1, 2, 3]);
}

#[test]
fn a_short_document_gets_the_pages_it_has() {
    // `last` on a one-page document is page 1, and a range past the end stops at it
    assert_eq!(picked("1-3,last", 1), vec![1]);
    assert_eq!(picked("4-9", 5), vec![4, 5]);
    assert_eq!(picked("8", 5), Vec::<usize>::new());
}

#[test]
fn page_zero_reversed_ranges_and_words_are_refused() {
    assert!("0".parse::<Pages>().unwrap_err().contains("from 1"));
    assert!("3-1".parse::<Pages>().unwrap_err().contains("ends before it starts"));
    assert!("first".parse::<Pages>().unwrap_err().contains("like 1-3,last"));
    assert!("1,,2".parse::<Pages>().is_err());
    assert!("".parse::<Pages>().is_err());
}

#[test]
fn it_reads_and_writes_the_same_text() {
    let p: Pages = " 1 - 3 , last ".parse().unwrap();
    assert_eq!(p.to_string(), "1-3,last");
    let s: PageSelection = serde_json::from_value(serde_json::json!({"reports/**": "1-3,last", "a/**": 2})).unwrap();
    assert_eq!(s.for_snapshot("reports/q4").map(ToString::to_string).as_deref(), Some("1-3,last"));
    assert_eq!(s.for_snapshot("a/b").map(ToString::to_string).as_deref(), Some("2"));
    assert_eq!(s.for_snapshot("other/x"), None);
    assert!(serde_json::from_value::<PageSelection>(serde_json::json!(true)).is_err());
}

#[test]
fn covers_is_true_only_when_no_page_is_dropped() {
    let p = |s: &str| s.parse::<Pages>().unwrap();
    assert!(p("all").covers(&p("1-3,last")));
    assert!(p("1-5,last").covers(&p("1-3,last")));
    assert!(p("1-3,last").covers(&p("3,last")));
    assert!(!p("1-3").covers(&p("1-3,last")));
    assert!(!p("1-3,last").covers(&p("all")));
    assert!(!p("last").covers(&p("4")));
    assert!(!p("1-2").covers(&p("2-3")));
}
