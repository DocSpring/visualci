//! Tool-call counters for the metrics (`/internal/renderer/metrics`): calls answered "busy" and calls stopped at their
//! deadline, by tool.

use super::{VisualCi, admin};

/// MCP tool calls answered "busy" because every slot was taken: `visualci_mcp_tool_busy_total` in the metrics.
static TOOL_BUSY: std::sync::Mutex<std::collections::BTreeMap<String, u64>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

fn count(counts: &std::sync::Mutex<std::collections::BTreeMap<String, u64>>, tool: &str) {
    let mut counts = counts.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    *counts.entry(tool.to_owned()).or_default() += 1;
}

/// Count a tool call answered "busy".
pub(super) fn record_tool_busy(tool: &str) {
    count(&TOOL_BUSY, tool);
}

/// Every name a tool-call counter can carry: the public tools, the admin server's (its shared tools are public ones)
/// and `unknown`.
fn tool_names() -> &'static [String] {
    static NAMES: std::sync::LazyLock<Vec<String>> = std::sync::LazyLock::new(|| {
        let mut names: std::collections::BTreeSet<String> =
            VisualCi::new().tool_router.list_all().into_iter().map(|t| t.name.to_string()).collect();
        names.extend(admin::tool_names());
        names.insert("unknown".to_owned());
        names.into_iter().collect()
    });
    &NAMES
}

/// `counts` by tool, with every tool this process has (at 0 until it counts one), so each series exists from a pod's
/// start: Prometheus's `increase()` takes a new series' first sample as its baseline, and would miss the first count
/// after each deploy (sc-10050).
fn by_every_tool(counts: &std::sync::Mutex<std::collections::BTreeMap<String, u64>>) -> Vec<(String, u64)> {
    let counts = counts.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut all: std::collections::BTreeMap<String, u64> = tool_names().iter().map(|n| (n.clone(), 0)).collect();
    all.extend(counts.iter().map(|(tool, n)| (tool.clone(), *n)));
    all.into_iter().collect()
}

/// The tool calls this process answered "busy", by tool, since it started.
#[must_use]
pub fn tool_busy() -> Vec<(String, u64)> {
    by_every_tool(&TOOL_BUSY)
}

/// MCP tool calls stopped at [`super::TOOL_DEADLINE`] by this process, by tool: `visualci_mcp_tool_timeouts_total` in the
/// metrics (`/internal/renderer/metrics`), alerted on when one tool's count rises by more than 3 in an hour.
static TOOL_TIMEOUTS: std::sync::Mutex<std::collections::BTreeMap<String, u64>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

/// Count a tool call stopped at its deadline. Callers pass only the names of tools that exist (`unknown` otherwise), so
/// the metric's labels stay few.
pub fn record_tool_timeout(tool: &str) {
    count(&TOOL_TIMEOUTS, tool);
}

/// The tool calls this process stopped at their deadline, by tool, since it started.
#[must_use]
pub fn tool_timeouts() -> Vec<(String, u64)> {
    by_every_tool(&TOOL_TIMEOUTS)
}
