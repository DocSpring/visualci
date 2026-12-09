//! This process's claims, for the metrics (`/internal/renderer/metrics`): how long each took, as a histogram
//! (`visualci_render_claim_seconds`, alerted on at p95 over 1 s), and the renders handed out by organization
//! (`visualci_render_claims_total`): the evidence that organizations take turns ([`super::claim`]) when two of them
//! queue at once.

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

/// The histogram's upper bounds, in seconds: a claim takes about 4 ms, and its lock waits up to 5 s.
const BUCKETS: [f64; 10] = [0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0];

#[derive(Default)]
struct Claims {
    /// Claims at or under each of [`BUCKETS`] (not yet cumulative), and the rest last.
    buckets: [u64; BUCKETS.len() + 1],
    seconds: f64,
    count: u64,
    by_organization: BTreeMap<i64, u64>,
}

static CLAIMS: Mutex<Claims> =
    Mutex::new(Claims { buckets: [0; BUCKETS.len() + 1], seconds: 0.0, count: 0, by_organization: BTreeMap::new() });

/// Count a claim that took `seconds`, handed or not; `organization` is the one served, when a render was handed out.
pub(super) fn record(seconds: f64, organization: Option<i64>) {
    let mut claims = CLAIMS.lock().unwrap_or_else(PoisonError::into_inner);
    let bucket = BUCKETS.iter().position(|&le| seconds <= le).unwrap_or(BUCKETS.len());
    claims.buckets[bucket] += 1;
    claims.seconds += seconds;
    claims.count += 1;
    if let Some(org) = organization {
        *claims.by_organization.entry(org).or_default() += 1;
    }
}

/// The claims' metrics in Prometheus's text format: a histogram (every bucket from a pod's start, at 0 until a claim
/// lands in it) and a counter by organization id.
#[must_use]
pub fn text() -> String {
    let claims = CLAIMS.lock().unwrap_or_else(PoisonError::into_inner);
    let mut out = String::from(
        "# HELP visualci_render_claim_seconds How long a renderer's claim took (picking, taking and recording the \
         turn), since this process started.\n# TYPE visualci_render_claim_seconds histogram\n",
    );
    let mut cumulative = 0;
    for (le, n) in BUCKETS.iter().zip(claims.buckets) {
        cumulative += n;
        out.push_str(&format!("visualci_render_claim_seconds_bucket{{le=\"{le}\"}} {cumulative}\n"));
    }
    out.push_str(&format!(
        "visualci_render_claim_seconds_bucket{{le=\"+Inf\"}} {}\nvisualci_render_claim_seconds_sum {}\n\
         visualci_render_claim_seconds_count {}\n",
        claims.count, claims.seconds, claims.count
    ));
    out.push_str(
        "# HELP visualci_render_claims_total Renders handed to renderers by organization id, since this process \
         started.\n# TYPE visualci_render_claims_total counter\n",
    );
    for (org, n) in &claims.by_organization {
        out.push_str(&format!("visualci_render_claims_total{{organization=\"{org}\"}} {n}\n"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claims_fill_cumulative_buckets_and_count_by_organization() {
        record(0.004, Some(7));
        record(0.3, None);
        record(9.0, Some(7));
        let text = text();
        // Other tests' claims may be counted in this process too: check what these add at least.
        let at = |le: &str| -> u64 {
            let line =
                text.lines().find(|l| l.starts_with(&format!("visualci_render_claim_seconds_bucket{{le=\"{le}\"}}")));
            line.and_then(|l| l.rsplit(' ').next()).and_then(|n| n.parse().ok()).unwrap()
        };
        assert!(at("0.005") >= 1 && at("0.5") >= at("0.005") + 1 && at("+Inf") >= at("5") + 1, "{text}");
        assert!(text.contains("visualci_render_claims_total{organization=\"7\"}"), "{text}");
        assert!(text.contains("# TYPE visualci_render_claim_seconds histogram"), "{text}");
    }
}
