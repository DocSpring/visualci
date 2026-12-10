use laravel::db::Json;
use laravel::model::model;
use laravel::str::Uuid;
use laravel::time::Timestamp;

/// A row of `builds`.
#[model(table = "builds")]
pub struct Build {
    pub id: i64,
    pub pid: Uuid,
    pub project_id: i64,
    pub number: i32,
    #[default]
    pub name: String,
    pub nonce: Option<String>,
    pub commit_sha: String,
    pub branch: String,
    pub pr_number: Option<i32>,
    /// The branch the pull request merges into, as CI named it (`None` without a pull request, or when CI didn't say):
    /// the build compares with what it approved (`baselines::base_branch`).
    pub base_branch: Option<String>,
    #[default]
    /// Ancestor commits, nearest first, at most 200: JSON until laravel/rust-framework#527 (PostgreSQL arrays).
    pub parent_commits: Json<Vec<String>>,
    #[default]
    pub mode: String,
    #[default]
    pub subset: bool,
    #[default]
    pub state: String,
    #[default]
    pub shard_total: i32,
    #[default]
    pub shards_finalized: Json<Vec<i32>>,
    pub base_build_id: Option<i64>,
    #[default]
    pub review_state: String,
    pub conclusion: Option<String>,
    #[default]
    pub stats: serde_json::Value,
    pub error: Option<String>,
    pub finalized_at: Option<Timestamp>,
    pub completed_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub config: Option<serde_json::Value>,
    #[default]
    pub warnings: serde_json::Value,
    #[default]
    pub environment: String,
    #[default]
    pub environment_info: serde_json::Value,
    #[default]
    pub charged: serde_json::Value,
    #[default]
    pub allow_empty: bool,
    pub superseded_by_build_id: Option<i64>,
    pub forge_check_id: Option<String>,
    pub error_code: Option<String>,
    pub created_by_user_id: Option<i64>,
    pub group_depth: Option<i32>,
    pub manifest_same_as_build_id: Option<i64>,
    pub empty_reason: Option<String>,
    /// The earlier build of the same suite and commit whose result this one shows: it was finalized with no
    /// snapshots (a rerun of only the failed jobs), see `domain::reruns`.
    pub covered_by_build_id: Option<i64>,
    /// The base branch's build of the suite this pull request's build waits for before it's compared
    /// (`processing::merges::wait_for_base`). Only meaningful while that build is still receiving or processing.
    pub waiting_for_build_id: Option<i64>,
    /// When it last stopped waiting for that build, so `/status` measures its processing from then.
    pub waited_until: Option<Timestamp>,
    /// Made by a fork pull request's run without a token (`http::api::fork_builds`): it spends only the open source
    /// pool, and only its own upload token reaches it.
    #[default]
    pub from_fork: bool,
}
