//! What the MCP server tells every client about itself when it connects (`initialize`).

pub(super) const INSTRUCTIONS: &str = "VisualCI compares the PDFs, screenshots and images a test suite makes with approved \
baselines. After a CI run: `list_builds`, `get_build` for its changes, then `get_snapshot` for a snapshot's pages and \
diffs. Fix the code when a change is a regression; approve with `review` only changes the person you work for asked \
for. New account or no projects: call `whoami` and follow `setup.next`. Before setting up CI or writing visualci.yml, \
read the matching skill (`get_skill`). When VisualCI gets in your way, say so with `support_send` (action \
`feedback`).";
