//! The full-size view's options: zoom, wrap, and the transition between pictures per device (contract/SPEC.md,
//! "Options"), with the transition's place in the model and the section's attributes.

use serde::Serialize;
use serde_json::{Map, Value};

use crate::Error;
use crate::model::Options;

/// The devices a transition can differ on: a touch screen narrower than 768 px is mobile, a wider one tablet, and
/// anything with a fine pointer or hover desktop.
pub const DEVICES: [&str; 3] = ["mobile", "tablet", "desktop"];
/// The transition's kinds, and each one's length in milliseconds when the options set none.
pub const TRANSITION_MS: [(&str, u64); 3] = [("none", 0), ("slide", 250), ("crossfade", 150)];
/// The transition per device when the options set none: slide on mobile and tablet, none on desktop.
pub const TRANSITION_DEFAULTS: [&str; 3] = ["slide", "slide", "none"];

/// A value for each device.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PerDevice<T> {
    pub mobile: T,
    pub tablet: T,
    pub desktop: T,
}

impl<T> PerDevice<T> {
    fn from_fn(mut f: impl FnMut(usize, &str) -> T) -> Self {
        PerDevice { mobile: f(0, DEVICES[0]), tablet: f(1, DEVICES[1]), desktop: f(2, DEVICES[2]) }
    }
    fn all(&self) -> [&T; 3] {
        [&self.mobile, &self.tablet, &self.desktop]
    }
}

fn default_ms(kind: &str) -> u64 {
    TRANSITION_MS.iter().find(|(k, _)| *k == kind).map_or(0, |(_, ms)| *ms)
}

/// One value for every device, or an object of any of DEVICES, each null or a value.
fn per_device(check: impl Fn(&Value) -> bool) -> impl Fn(&Value) -> bool {
    move |v| match v {
        Value::Object(m) => m.iter().all(|(k, x)| DEVICES.contains(&k.as_str()) && (x.is_null() || check(x))),
        v => check(v),
    }
}

fn for_device<'a>(v: Option<&'a Value>, device: &str) -> Option<&'a Value> {
    match v? {
        Value::Object(m) => m.get(device).filter(|x| !x.is_null()),
        v => Some(v),
    }
}

/// The options `transition` and `transitionDuration`, validated in the contract's order and resolved per device.
pub(crate) fn transitions(options: &Options) -> Result<(PerDevice<String>, PerDevice<u64>), Error> {
    let kind = options
        .get("transition", per_device(|x| x.as_str().is_some_and(|s| TRANSITION_MS.iter().any(|(k, _)| *k == s))))?;
    let ms = options.get(
        "transitionDuration",
        per_device(|x| x.as_f64().is_some_and(|n| n.is_finite() && n.fract() == 0.0 && (0.0..=5000.0).contains(&n))),
    )?;
    let kinds = PerDevice::from_fn(|i, d| {
        for_device(kind, d).and_then(Value::as_str).unwrap_or(TRANSITION_DEFAULTS[i]).to_string()
    });
    let kinds_at = kinds.all().map(String::clone);
    let durations = PerDevice::from_fn(|i, d| {
        for_device(ms, d).and_then(Value::as_f64).map_or(default_ms(&kinds_at[i]), |n| n as u64)
    });
    Ok((kinds, durations))
}

/// The section's attributes: the transition per device as "mobile tablet desktop" lists, when it isn't the default.
pub(crate) fn transition_attrs(kinds: &PerDevice<String>, ms: &PerDevice<u64>) -> String {
    let (k, m) = (kinds.all(), ms.all());
    if (0..3).all(|i| k[i] == TRANSITION_DEFAULTS[i] && *m[i] == default_ms(k[i])) {
        return String::new();
    }
    let k = k.map(String::as_str).join(" ");
    let m = m.map(u64::to_string).join(" ");
    format!(r#" data-vg-transition="{k}" data-vg-transition-ms="{m}""#)
}

impl Options {
    /// Zoom in the full-size view, by gestures and keys only: on by default, `false` turns it off.
    pub fn zoom(self, on: bool) -> Self {
        self.set("zoom", on.into())
    }
    /// Previous and next in the full-size view go round, from the last screen to the first and back: on by default,
    /// `false` stops them at the ends.
    pub fn wrap(self, on: bool) -> Self {
        self.set("wrap", on.into())
    }
    /// How the full-size view goes from one picture to the next on every device: `"none"` (an instant swap),
    /// `"slide"` or `"crossfade"`. By default slide on mobile and tablet, none on desktop.
    pub fn transition(self, kind: &str) -> Self {
        self.set("transition", kind.into())
    }
    /// The transition on one device (`"mobile"`, `"tablet"` or `"desktop"`); the others keep theirs.
    pub fn transition_on(self, device: &str, kind: &str) -> Self {
        self.set_for_device("transition", device, kind.into())
    }
    /// The transition's length in milliseconds on every device, from 0 to 5000. By default 250 for slide, 150 for
    /// crossfade.
    pub fn transition_duration(self, ms: u64) -> Self {
        self.set("transitionDuration", ms.into())
    }
    /// The transition's length on one device.
    pub fn transition_duration_on(self, device: &str, ms: u64) -> Self {
        self.set_for_device("transitionDuration", device, ms.into())
    }
    fn set_for_device(mut self, key: &str, device: &str, value: Value) -> Self {
        let entry = self.raw.entry(key).or_insert_with(|| Value::Object(Map::new()));
        if !entry.is_object() {
            // One value for every device so far: each keeps it.
            let all = entry.clone();
            *entry = Value::Object(DEVICES.iter().map(|d| (d.to_string(), all.clone())).collect());
        }
        if let Value::Object(m) = entry {
            m.insert(device.into(), value);
        }
        self
    }
}
