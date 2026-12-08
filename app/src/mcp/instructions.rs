//! What the MCP server tells every client about itself when it connects (`initialize`).

pub(super) const INSTRUCTIONS: &str = "VisualCI compares the PDFs, screenshots and images a test suite makes with approved \
baselines. After a CI run: `list_builds`, `get_build` for its changes, then `get_snapshot` for pages and diffs. Fix \
regressions; approve with `review` only changes the person you work for asked for. No projects yet: call `whoami` and \
follow `setup.next`. Read the matching skill (`get_skill`) before setting up CI or writing visualci.yml. Sharing a \
token? Pass your own name as `agent` when reviewing or commenting. When VisualCI gets in your way, say so with \
`support_send` (action `feedback`).";
