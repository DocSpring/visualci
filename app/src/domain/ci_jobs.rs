//! The CI job a request comes from (sc-12987): the CLI sends it as `x-visualci-ci-job: <job>.<attempt>`, two hashes,
//! the first the same whenever that job is rerun, the second different on each attempt. Only compared: a later attempt
//! of the same job replaces the snapshots its earlier attempt sent (`snapshots::register_all`) and reopens the build
//! that attempt closed (`reruns::reopen`). Requests without it (an older CLI, an agent, a provider the CLI can't name)
//! are treated as before.

/// A CI job and its attempt, as the CLI hashed them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CiJob {
    pub job: String,
    pub attempt: String,
}

impl CiJob {
    /// The header's value, or `None` for anything else than two runs of 1 to 64 hex digits joined by a dot.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        let hex = |s: &str| (1..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_hexdigit());
        let (job, attempt) = value.trim().split_once('.')?;
        (hex(job) && hex(attempt))
            .then(|| Self { job: job.to_ascii_lowercase(), attempt: attempt.to_ascii_lowercase() })
    }
}

#[cfg(test)]
mod tests {
    use super::CiJob;

    #[test]
    fn parses_two_hashes_only() {
        let job = CiJob::parse("AB12.cd34").unwrap();
        assert_eq!((job.job.as_str(), job.attempt.as_str()), ("ab12", "cd34"));
        for bad in ["", "ab12", ".cd", "ab.", "ab.cd.ef", "xy.cd", &format!("{}.a", "a".repeat(65))] {
            assert_eq!(CiJob::parse(bad), None, "{bad}");
        }
    }
}
