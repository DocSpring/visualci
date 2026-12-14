//! Which CI job, and which attempt of it, is talking to VisualCI (sc-12987). Sent with every request as one header,
//! [`HEADER`]: a server that doesn't know it ignores it. With it, a later attempt of the same job (a rerun of the
//! failed jobs) replaces the snapshots its earlier attempt sent to the build, and reopens the build that attempt
//! closed, while two different jobs sending one name in one run still conflict.
//!
//! The job is what stays the same when it's rerun (its name in the pipeline, its parallel index); the attempt is what
//! changes (the job's own number, or the run's attempt). `VISUALCI_CI_JOB` adds what the provider can't name: the
//! GitHub Action sets it to the matrix leg's index. Both are hashed: the server only compares them, and names may
//! hold any character. A provider without a dependable attempt sends nothing, and the server treats its uploads as
//! before.

/// The request header: `<job>.<attempt>`, each the first 32 hex characters of a SHA-256.
pub const HEADER: &str = "x-visualci-ci-job";

/// The CI job's name and attempt, as its provider sets them.
pub fn identity(env: &dyn Fn(&str) -> Option<String>, provider: Option<&str>) -> Option<(String, String)> {
    let get = |k: &str| env(k).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    // A job's parallel copies are different jobs: their index is part of the job.
    let with = |job: String, index: Option<String>| index.map_or_else(|| job.clone(), |i| format!("{job}#{i}"));
    let (job, attempt) = match provider? {
        // A rerun from failed is a new workflow, whose jobs get new numbers
        "circleci" => (with(get("CIRCLE_JOB")?, get("CIRCLE_NODE_INDEX")), get("CIRCLE_BUILD_NUM")?),
        // Re-running failed jobs is a new attempt of the same run. A matrix's legs share the job's name, so two legs
        // sending one name in one attempt still conflict.
        "github" | "forgejo" => (
            format!("{}/{}", get("GITHUB_WORKFLOW").unwrap_or_default(), get("GITHUB_JOB")?),
            format!("{}.{}", get("GITHUB_RUN_ID")?, get("GITHUB_RUN_ATTEMPT")?),
        ),
        // Retrying a job keeps its pipeline and name (with its `1/4` parallel suffix) and gives it a new id
        "gitlab" => (get("CI_JOB_NAME")?, get("CI_JOB_ID")?),
        "buildkite" => (with(get("BUILDKITE_STEP_ID")?, get("BUILDKITE_PARALLEL_JOB")), get("BUILDKITE_JOB_ID")?),
        "semaphore" => (get("SEMAPHORE_JOB_NAME")?, get("SEMAPHORE_JOB_ID")?),
        // A restart is a new pipeline number
        "woodpecker" => (
            format!("{}/{}", get("CI_WORKFLOW_NAME").unwrap_or_default(), get("CI_STEP_NAME")?),
            get("CI_PIPELINE_NUMBER")?,
        ),
        // A replay or a restart from a stage is a new build number
        "jenkins" => (with(get("JOB_NAME")?, get("STAGE_NAME")), get("BUILD_NUMBER")?),
        _ => return None,
    };
    // What the provider can't tell apart, such as a GitHub Actions matrix's legs: the GitHub Action sets the leg's index
    let job = with(job, get("VISUALCI_CI_JOB"));
    Some((format!("{}:{job}", provider?), attempt))
}

/// The header's value for this process's CI job, if it has one.
pub fn header() -> Option<&'static str> {
    static VALUE: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    VALUE
        .get_or_init(|| {
            let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
            let provider = crate::ci::detect(&env, &|_| None).provider;
            identity(&env, provider).map(|(job, attempt)| value(&job, &attempt))
        })
        .as_deref()
}

/// The request, with the [`HEADER`] when this process runs in a CI job it can name.
pub fn sent_with(request: reqwest::blocking::RequestBuilder) -> reqwest::blocking::RequestBuilder {
    match header() {
        Some(job) => request.header(HEADER, job),
        None => request,
    }
}

/// `<job>.<attempt>`, hashed.
pub fn value(job: &str, attempt: &str) -> String {
    let hash = |s: &str| visualci_core::sha256_hex(s.as_bytes())[..32].to_string();
    format!("{}.{}", hash(job), hash(attempt))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(provider: &str, vars: &[(&str, &str)]) -> Option<(String, String)> {
        let vars: Vec<(String, String)> = vars.iter().map(|(k, v)| ((*k).to_string(), (*v).to_string())).collect();
        identity(&|k| vars.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone()), Some(provider))
    }

    #[test]
    fn a_rerun_is_the_same_job_in_a_new_attempt() {
        let circle =
            |num| of("circleci", &[("CIRCLE_JOB", "rspec"), ("CIRCLE_NODE_INDEX", "2"), ("CIRCLE_BUILD_NUM", num)]);
        let (first, rerun) = (circle("101").unwrap(), circle("140").unwrap());
        assert_eq!(first.0, "circleci:rspec#2");
        assert_eq!(first.0, rerun.0);
        assert_ne!(first.1, rerun.1);
        // Another parallel copy is another job
        let other = of("circleci", &[("CIRCLE_JOB", "rspec"), ("CIRCLE_NODE_INDEX", "3"), ("CIRCLE_BUILD_NUM", "102")]);
        assert_ne!(other.unwrap().0, first.0);

        let gh = |attempt| {
            of(
                "github",
                &[
                    ("GITHUB_WORKFLOW", "CI"),
                    ("GITHUB_JOB", "e2e"),
                    ("GITHUB_RUN_ID", "9"),
                    ("GITHUB_RUN_ATTEMPT", attempt),
                ],
            )
        };
        assert_eq!(gh("1").unwrap(), ("github:CI/e2e".to_string(), "9.1".to_string()));
        assert_eq!(gh("2").unwrap().1, "9.2");
        // A matrix's legs share GITHUB_JOB: VISUALCI_CI_JOB tells them apart, the same in every attempt
        let leg = |index, attempt| {
            of(
                "github",
                &[
                    ("GITHUB_JOB", "e2e"),
                    ("GITHUB_RUN_ID", "9"),
                    ("GITHUB_RUN_ATTEMPT", attempt),
                    ("VISUALCI_CI_JOB", index),
                ],
            )
            .unwrap()
        };
        assert_eq!(leg("1", "1").0, "github:/e2e#1");
        assert_eq!(leg("1", "2").0, leg("1", "1").0);
        assert_ne!(leg("0", "1").0, leg("1", "1").0);

        let lab = of("gitlab", &[("CI_JOB_NAME", "visual 1/4"), ("CI_JOB_ID", "77")]).unwrap();
        assert_eq!(lab, ("gitlab:visual 1/4".to_string(), "77".to_string()));
    }

    #[test]
    fn without_an_attempt_or_a_known_provider_there_is_none() {
        assert_eq!(of("circleci", &[("CIRCLE_JOB", "rspec")]), None);
        assert_eq!(of("github", &[("GITHUB_JOB", "e2e"), ("GITHUB_RUN_ID", "9")]), None);
        assert_eq!(of("travis", &[("TRAVIS_JOB_NUMBER", "3.1")]), None);
        assert_eq!(identity(&|_| None, None), None);
    }

    #[test]
    fn the_value_is_two_hashes() {
        let v = value("circleci:rspec#2", "101");
        let (job, attempt) = v.split_once('.').unwrap();
        assert_eq!((job.len(), attempt.len()), (32, 32));
        assert!(v.bytes().all(|b| b.is_ascii_hexdigit() || b == b'.'));
        assert_eq!(v, value("circleci:rspec#2", "101"));
        assert_ne!(v, value("circleci:rspec#2", "140"));
    }
}
