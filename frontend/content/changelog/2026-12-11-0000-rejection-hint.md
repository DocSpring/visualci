A rejected build says how to clear its rejection: push a fix, or re-run the suite's capture on the newest commit if the change was flaky. The build page shows it in one line; the check and the MCP answers explain it in full, and say which build a carried rejection came from.

An agent can reject a change as flaky (`review` with `reason: "flaky"`). The check then reads "rejected as flaky: re-capture", and it still fails until a fresh capture. A build that skipped the suite after a rejected one no longer says to review that build.
