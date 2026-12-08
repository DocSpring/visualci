//! Tests of [`super`]: reading a tolerance, and whether a page is within it.

use super::*;
use serde_json::json;

#[test]
fn a_tolerance_is_pixels_or_a_percentage_and_nothing_else() {
    assert_eq!("200px".parse(), Ok(MaxChanged::Pixels(200)));
    assert_eq!(" 200 px ".parse(), Ok(MaxChanged::Pixels(200)));
    assert_eq!("0.5%".parse(), Ok(MaxChanged::Percent(0.5)));
    assert_eq!("0%".parse(), Ok(MaxChanged::Percent(0.0)));
    for bad in ["200", "0.5", "-1px", "1.5px", "px", "%", "101%", "-1%", "200 pixels", ""] {
        assert!(bad.parse::<MaxChanged>().is_err(), "{bad:?}");
    }
    assert_eq!(MaxChanged::Pixels(200).to_string(), "200px");
    assert_eq!(MaxChanged::Percent(0.5).to_string(), "0.5%");
}

#[test]
fn a_page_just_under_or_at_the_limit_is_within_it_and_one_over_isnt() {
    let px = MaxChanged::Pixels(200);
    assert!(px.allows(199, 0.0));
    assert!(px.allows(200, 0.0));
    assert!(!px.allows(201, 0.0));
    // 0.5% of a 1000x1000 page is 5000 pixels: at the limit, the fraction's rounding doesn't push it over.
    let pc = MaxChanged::Percent(0.5);
    assert!(pc.allows(4999, 4999.0 / 1e6));
    assert!(pc.allows(5000, 5000.0 / 1e6));
    assert!(!pc.allows(5001, 5001.0 / 1e6));
    assert!(MaxChanged::Percent(0.0).allows(0, 0.0));
    assert!(!MaxChanged::Percent(0.0).allows(1, 1e-6));
}

#[test]
fn a_wider_tolerance_is_more_than_none_a_smaller_one_or_one_in_another_unit() {
    let px = MaxChanged::Pixels(200);
    assert!(px.wider_than(None));
    assert!(px.wider_than(Some(&MaxChanged::Pixels(100))));
    assert!(!px.wider_than(Some(&MaxChanged::Pixels(200))));
    assert!(!px.wider_than(Some(&MaxChanged::Pixels(300))));
    assert!(px.wider_than(Some(&MaxChanged::Percent(5.0))));
    assert!(!MaxChanged::Percent(0.1).wider_than(Some(&MaxChanged::Percent(0.5))));
}

#[test]
fn the_file_sets_one_tolerance_or_one_by_glob_and_the_longest_glob_wins() {
    let one: Tolerance = serde_json::from_value(json!("1%")).expect("one");
    assert_eq!(one.for_snapshot("any/thing"), Some(MaxChanged::Percent(1.0)));
    let by: Tolerance =
        serde_json::from_value(json!({ "screenshots/**": "200px", "screenshots/charts/**": "2%" })).expect("by glob");
    assert_eq!(by.for_snapshot("screenshots/home"), Some(MaxChanged::Pixels(200)));
    assert_eq!(by.for_snapshot("screenshots/charts/line"), Some(MaxChanged::Percent(2.0)));
    assert_eq!(by.for_snapshot("pdfs/invoice"), None);
    assert_eq!(
        serde_json::to_value(&by).expect("written"),
        json!({ "screenshots/**": "200px", "screenshots/charts/**": "2%" })
    );
    for bad in [json!(200), json!(0.5), json!({ "a/**": 5 }), json!({ "a/**": "five" }), json!(["1%"])] {
        assert!(serde_json::from_value::<Tolerance>(bad.clone()).is_err(), "{bad}");
    }
    let bad_glob: Tolerance = serde_json::from_value(json!({ "a/[": "1px" })).expect("read");
    assert!(bad_glob.validate().is_err());
}
