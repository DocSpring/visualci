//! Whether a build's settings could hide a change its base build's would show ([`BuildSettings::hides_more_than`]),
//! and the settings shown when they do ([`BuildSettings::review_settings`]).

use visualci_core::page_selection::{PageSelection, Pages};
use visualci_core::tolerance::MaxChanged;

use super::BuildSettings;

impl BuildSettings<'_> {
    /// The settings that decide what counts as a change, as JSON: the ignore rules and thresholds in force. Shown as
    /// the "visualci.yml" item when they hide more than the base build's.
    pub fn review_settings(&self) -> serde_json::Value {
        let threshold: serde_json::Value = if self.thresholds.is_empty() {
            self.project.threshold.map_or_else(|| "default".into(), |t| serde_json::json!(t))
        } else {
            self.thresholds
                .iter()
                .map(|(_, g, t)| (g.clone(), serde_json::json!(t)))
                .collect::<serde_json::Map<_, _>>()
                .into()
        };
        let mut out = serde_json::json!({
            "ignore": self.rules.iter().map(|(_, r)| r).collect::<Vec<_>>(),
            "ignore_from": self.source,
            "threshold": threshold,
        });
        // Only when one is set, so settings without it read as they did before it existed.
        let tolerances = self.tolerances();
        let max_changed: serde_json::Value = if tolerances.is_empty() {
            crate::domain::projects::max_changed(self.project).map_or(serde_json::Value::Null, |t| t.to_string().into())
        } else {
            tolerances.iter().map(|(g, t)| (g.clone(), t.to_string().into())).collect::<serde_json::Map<_, _>>().into()
        };
        if !max_changed.is_null() {
            out["max_changed"] = max_changed;
        }
        if let Some(a) = self.config.as_ref().and_then(|c| c.anti_aliasing.as_ref()) {
            out["anti_aliasing"] = serde_json::json!(a);
        }
        if let Some(p) = self.config.as_ref().and_then(|c| c.pages.as_ref()) {
            out["pages"] = serde_json::json!(p);
        }
        if let Some(c) = self.config.as_ref().filter(|c| !c.derived.is_empty()) {
            out["derived"] = serde_json::json!(c.derived);
        }
        out
    }

    /// Whether these settings could hide a change the base build's settings would show: an ignore rule (glob and path,
    /// pattern, PDF text pattern, region or rectangle) the base didn't have, any change to `derived`, or a higher threshold,
    /// wider `max_changed` or fewer `pages` for some glob.
    pub fn hides_more_than(&self, base: &BuildSettings<'_>) -> bool {
        let pairs = |s: &BuildSettings<'_>| -> std::collections::HashSet<(String, String)> {
            s.rules
                .iter()
                .flat_map(|(_, r)| {
                    r.json_paths
                        .iter()
                        .map(|p| (r.snapshots.clone(), format!("json:{p}")))
                        .chain(r.text_patterns.iter().map(|p| (r.snapshots.clone(), format!("text:{p}"))))
                        .chain(r.pdf_text_patterns.iter().map(|p| (r.snapshots.clone(), format!("pdf_text:{p}"))))
                        .chain(r.region.iter().map(|e| (r.snapshots.clone(), format!("region:{e:?}"))))
                        .chain(r.rects.iter().map(|x| (r.snapshots.clone(), format!("rect:{x:?}"))))
                        .collect::<Vec<_>>()
                })
                .collect()
        };
        let (base_pairs, base_derived) = (pairs(base), crate::domain::derived::pairs(base.config.as_ref()));
        if pairs(self).iter().any(|p| !base_pairs.contains(p))
            || crate::domain::derived::pairs(self.config.as_ref()) != base_derived
        {
            return true;
        }
        let base_threshold = |glob: &str| {
            base.thresholds
                .iter()
                .find(|(_, g, _)| g == glob)
                .or_else(|| base.thresholds.iter().find(|(_, g, _)| g == "**"))
                // An unset project threshold counts as exact here: the default for a PDF
                .map_or(base.project.threshold.unwrap_or(0.0), |(_, _, t)| *t)
        };
        if self.thresholds.iter().any(|(_, g, t)| *t > base_threshold(g) + f64::EPSILON) {
            return true;
        }
        // `anti_aliasing: ignore` for a glob the base counted it for (an unset project setting counts it: a PDF's
        // default)
        let base_aa = base.anti_aliasing_globs();
        let base_ignores = |glob: &str| {
            base_aa
                .iter()
                .find(|(g, _)| g == glob)
                .or_else(|| base_aa.iter().find(|(g, _)| g == "**"))
                .map_or(base.project.ignore_anti_aliasing.unwrap_or(false), |(_, a)| *a)
        };
        if self.anti_aliasing_globs().iter().any(|(g, ignored)| *ignored && !base_ignores(g)) {
            return true;
        }
        // Fewer pages compared, both ways round as below (sc-12360)
        let covers = |by: &BuildSettings<'_>, glob: &str, other: Option<&Pages>| match (by.pages_for_glob(glob), other)
        {
            (None, _) => true,
            (Some(p), None) => p.is_all(),
            (Some(p), Some(o)) => p.covers(o),
        };
        if self.pages_by_glob().iter().any(|(g, _)| !covers(self, g, base.pages_for_glob(g).as_ref()))
            || base.pages_by_glob().iter().any(|(g, p)| !covers(self, g, Some(p)))
        {
            return true;
        }
        // Both ways round: a new or larger entry, and an entry removed so that its snapshots fall back to a larger one
        // (a broader glob's, or the project's).
        self.tolerances().iter().any(|(g, t)| t.wider_than(base.tolerance_for_glob(g).as_ref()))
            || base.tolerances().iter().any(|(g, t)| self.tolerance_for_glob(g).is_some_and(|h| h.wider_than(Some(t))))
    }

    /// The tolerance a glob's snapshots get: the file's entry for exactly that glob, else its `**`, else the project's.
    /// The file's `anti_aliasing` by glob, `true` where it's ignored (one value is the glob `**`).
    fn anti_aliasing_globs(&self) -> Vec<(String, bool)> {
        use visualci_core::anti_aliasing::AntiAliasingRule;
        match self.config.as_ref().and_then(|c| c.anti_aliasing.as_ref()) {
            Some(AntiAliasingRule::All(a)) => vec![("**".to_string(), a.ignored())],
            Some(AntiAliasingRule::ByGlob(map)) => map.iter().map(|(g, a)| (g.clone(), a.ignored())).collect(),
            None => vec![],
        }
    }

    fn pages_by_glob(&self) -> Vec<(String, Pages)> {
        self.config.as_ref().and_then(|c| c.pages.as_ref()).map(PageSelection::by_glob).unwrap_or_default()
    }

    /// The pages a glob's documents get: the file's entry for exactly that glob, else its `**`; `None` is every page.
    fn pages_for_glob(&self, glob: &str) -> Option<Pages> {
        let all = self.pages_by_glob();
        all.iter().find(|(g, _)| g == glob).or_else(|| all.iter().find(|(g, _)| g == "**")).map(|(_, p)| p.clone())
    }

    fn tolerance_for_glob(&self, glob: &str) -> Option<MaxChanged> {
        let tolerances = self.tolerances();
        tolerances
            .iter()
            .find(|(g, _)| g == glob)
            .or_else(|| tolerances.iter().find(|(g, _)| g == "**"))
            .map(|(_, t)| *t)
            .or_else(|| crate::domain::projects::max_changed(self.project))
    }
}
