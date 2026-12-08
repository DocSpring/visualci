//! Derived snapshots: pictures of other snapshots, such as a landing page that shows the app's screens. When a screen
//! changes, so does every page that shows it; once the screen's change is approved, a reviewer has nothing to add on
//! the pictures of it. `derived` in visualci.yml names them and their sources. The uploader says where in its own
//! pixels each derived snapshot draws its sources (`meta.derived_rects`), and a change settles only when every changed
//! pixel lies inside those rectangles: a change to the page's own copy waits for a person, whatever else changed.

use globset::GlobMatcher;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::config::glob;
use crate::diff::Region;

/// At most this many `derived` rules, and this many `from` globs in each.
pub const MAX_RULES: usize = 50;
/// At most this many rectangles in a snapshot's `meta.derived_rects`.
pub const MAX_RECTS: usize = 100;
/// The snapshot's `meta` key the uploader puts the rectangles in: `[[x, y, width, height, "source"], …]` in its own
/// pixels, each with the name of the snapshot it draws there.
pub const RECTS: &str = "derived_rects";

/// Snapshots that are pictures of other snapshots, and the snapshots they show.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Derived {
    /// The pictures, as a glob over snapshot names: `screenshots/landing/**`.
    pub snapshots: String,
    /// The snapshots they show: one glob or a list. A snapshot `snapshots` matches is never its own source.
    pub from: Globs,
}

/// One glob, or a list of them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Globs {
    One(String),
    Many(Vec<String>),
}

impl Globs {
    #[must_use]
    pub fn all(&self) -> &[String] {
        match self {
            Self::One(g) => std::slice::from_ref(g),
            Self::Many(gs) => gs,
        }
    }
}

/// # Errors
/// A message naming the first problem.
pub fn validate(rules: &[Derived]) -> Result<(), String> {
    if rules.len() > MAX_RULES {
        return Err(format!("derived: at most {MAX_RULES} rules"));
    }
    for (i, r) in rules.iter().enumerate() {
        glob(&r.snapshots).map_err(|e| format!("derived[{i}].snapshots: {e}"))?;
        let from = r.from.all();
        if from.is_empty() || from.len() > MAX_RULES {
            return Err(format!("derived[{i}].from: 1 to {MAX_RULES} snapshot globs"));
        }
        for g in from {
            glob(g).map_err(|e| format!("derived[{i}].from: {e}"))?;
        }
    }
    Ok(())
}

/// A rule with its globs parsed. A glob that doesn't parse matches nothing.
pub struct Compiled {
    snapshots: Option<GlobMatcher>,
    from: Vec<GlobMatcher>,
}

impl Compiled {
    #[must_use]
    pub fn new(rule: &Derived) -> Self {
        Self {
            snapshots: glob(&rule.snapshots).ok(),
            from: rule.from.all().iter().filter_map(|g| glob(g).ok()).collect(),
        }
    }

    /// Whether the snapshot is one of the rule's pictures.
    #[must_use]
    pub fn is_derived(&self, name: &str) -> bool {
        self.snapshots.as_ref().is_some_and(|m| m.is_match(name))
    }

    /// Whether the snapshot is one of the rule's sources (never one of its pictures).
    #[must_use]
    pub fn is_source(&self, name: &str) -> bool {
        !self.is_derived(name) && self.from.iter().any(|m| m.is_match(name))
    }
}

/// Where a derived snapshot draws one of its sources.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shown {
    pub region: Region,
    /// The source's snapshot name.
    pub source: String,
}

/// The rectangles a snapshot's `meta` says it draws its sources in, each rounded outwards to whole pixels. `None` when
/// it names none, or any isn't four non-negative numbers and a source's name (a browser's bounding boxes are
/// fractional).
#[must_use]
pub fn rects(meta: &serde_json::Value) -> Option<Vec<Shown>> {
    let list = meta.get(RECTS)?.as_array()?;
    if list.is_empty() || list.len() > MAX_RECTS {
        return None;
    }
    let cap = f64::from(crate::config::MAX_MASK_PIXELS);
    list.iter()
        .map(|r| {
            let [x, y, w, h, source] = r.as_array()?.as_slice() else { return None };
            let source = source.as_str().filter(|s| !s.is_empty() && s.len() <= 1000)?.to_string();
            let n: Vec<f64> = [x, y, w, h].into_iter().map(serde_json::Value::as_f64).collect::<Option<_>>()?;
            let [x, y, w, h] = n[..] else { return None };
            if [x, y, w, h].iter().any(|v| !v.is_finite() || *v < 0.0 || *v > cap) {
                return None;
            }
            // Whole pixels only, within the cap checked above
            #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let (x0, y0, x1, y1) = (x.floor() as u32, y.floor() as u32, (x + w).ceil() as u32, (y + h).ceil() as u32);
            Some(Shown { region: Region { x: x0, y: y0, width: x1 - x0, height: y1 - y0 }, source })
        })
        .collect()
}

/// Where `a` and `b` overlap, if they do.
#[must_use]
pub fn intersection(a: Region, b: Region) -> Option<Region> {
    let (x0, y0) = (a.x.max(b.x), a.y.max(b.y));
    let x1 = (a.x.saturating_add(a.width)).min(b.x.saturating_add(b.width));
    let y1 = (a.y.saturating_add(a.height)).min(b.y.saturating_add(b.height));
    (x1 > x0 && y1 > y0).then(|| Region { x: x0, y: y0, width: x1 - x0, height: y1 - y0 })
}

/// The parts of `region` outside every one of `rects`.
#[must_use]
pub fn outside(region: Region, rects: &[Region]) -> Vec<Region> {
    let mut left = vec![region];
    for r in rects {
        left = left.into_iter().flat_map(|a| subtract(a, *r)).collect();
    }
    left
}

/// `a` with `b` taken out: up to four rectangles (above, below, left of and right of `b`).
fn subtract(a: Region, b: Region) -> Vec<Region> {
    let (ax1, ay1, bx1, by1) =
        (a.x + a.width, a.y + a.height, b.x.saturating_add(b.width), b.y.saturating_add(b.height));
    if b.x >= ax1 || bx1 <= a.x || b.y >= ay1 || by1 <= a.y {
        return vec![a];
    }
    let (top, bottom) = (b.y.max(a.y), by1.min(ay1));
    let parts = [
        Region { x: a.x, y: a.y, width: a.width, height: top - a.y },
        Region { x: a.x, y: bottom, width: a.width, height: ay1 - bottom },
        Region { x: a.x, y: top, width: b.x.max(a.x) - a.x, height: bottom - top },
        Region { x: bx1.min(ax1), y: top, width: ax1 - bx1.min(ax1), height: bottom - top },
    ];
    parts.into_iter().filter(|p| p.width > 0 && p.height > 0).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const fn r(x: u32, y: u32, width: u32, height: u32) -> Region {
        Region { x, y, width, height }
    }

    #[test]
    fn what_lies_outside_the_rects() {
        assert!(outside(r(10, 10, 20, 20), &[r(0, 0, 100, 100)]).is_empty());
        assert_eq!(outside(r(10, 10, 20, 20), &[r(50, 50, 10, 10)]), vec![r(10, 10, 20, 20)]);
        // A region over two figures and the gap between them: the gap is left
        assert_eq!(outside(r(0, 0, 100, 10), &[r(0, 0, 40, 10), r(60, 0, 40, 10)]), vec![r(40, 0, 20, 10)]);
        let ring = outside(r(0, 0, 30, 30), &[r(10, 10, 10, 10)]);
        assert_eq!(ring.iter().map(|p| p.width * p.height).sum::<u32>(), 800);
    }

    #[test]
    fn rects_round_outwards_and_refuse_anything_else() {
        let shown = Shown { region: r(10, 20, 101, 51), source: "app/a".into() };
        assert_eq!(rects(&json!({ RECTS: [[10.5, 20.2, 100, 50.1, "app/a"]] })), Some(vec![shown]));
        assert_eq!(rects(&json!({ RECTS: [[1, 2, 3, 4]] })), None, "no source named");
        assert_eq!(rects(&json!({ RECTS: [[1, 2, 3, 4, ""]] })), None);
        assert_eq!(rects(&json!({})), None);
        assert_eq!(rects(&json!({ RECTS: [] })), None);
        assert_eq!(rects(&json!({ RECTS: [[1, 2, 3]] })), None);
        assert_eq!(rects(&json!({ RECTS: [[-1, 2, 3, 4, "app/a"]] })), None);
        assert_eq!(intersection(r(0, 0, 10, 10), r(5, 5, 10, 10)), Some(r(5, 5, 5, 5)));
        assert_eq!(intersection(r(0, 0, 10, 10), r(10, 0, 10, 10)), None);
        assert_eq!(rects(&json!({ RECTS: "everywhere" })), None);
    }

    #[test]
    fn a_rule_reads_one_glob_or_a_list_and_never_sources_itself() {
        let config = crate::config::Config::from_json(&json!({ "derived": [
            { "snapshots": "site/**", "from": "app/**" },
            { "snapshots": "docs/**", "from": ["app/a/**", "docs/**"] },
        ] }))
        .unwrap();
        let one = Compiled::new(&config.derived[0]);
        assert!(one.is_derived("site/home") && one.is_source("app/x") && !one.is_source("site/home"));
        let two = Compiled::new(&config.derived[1]);
        assert!(two.is_source("app/a/b") && !two.is_source("docs/x"));
        let bad = json!({ "derived": [{ "snapshots": "site/**", "from": [] }] });
        assert!(crate::config::Config::from_json(&bad).unwrap_err().contains("derived[0].from"));
        let bad = json!({ "derived": [{ "snapshots": "", "from": "app/**" }] });
        assert!(crate::config::Config::from_json(&bad).unwrap_err().contains("derived[0].snapshots"));
    }
}
