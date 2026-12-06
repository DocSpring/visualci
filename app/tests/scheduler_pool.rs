//! The scheduler's database pool (`console::scheduler_pool`): the tasks that dispatch a job, and the builds sweep, run
//! one after another; the daily tasks beside them never fall due together; and `schedule:run`'s smaller pool is raised.

use app::console::scheduler_pool::{MIN_POOL, raise};
use laravel::testing::prelude::*;

/// Whether a cron field (`*`, `*/n` or a number) takes `value`; anything else fails, so a new kind is counted.
fn matches(field: &str, value: u32) -> bool {
    if field == "*" {
        return true;
    }
    if let Some(step) = field.strip_prefix("*/") {
        return value.is_multiple_of(step.parse::<u32>().expect("a step"));
    }
    field.parse::<u32>().unwrap_or_else(|_| panic!("a cron field this test reads: {field}")) == value
}

/// The tasks that run beside the blocking ones: the commands, and the projects purge.
fn alongside(task: &serde_json::Value) -> bool {
    task["command"].as_str().is_some_and(|c| c.starts_with("app ")) || task["description"] == "projects-purge"
}

/// Every `schedule.job(` and `schedule.call(` statement in `app/src`, but the projects purge's, has `.blocking()`.
fn find_unblocked(dir: &std::path::Path, found: &mut Vec<String>) {
    for entry in std::fs::read_dir(dir).expect("app/src") {
        let path = entry.expect("an entry").path();
        if path.is_dir() {
            find_unblocked(&path, found);
        } else if path.extension().is_some_and(|e| e == "rs") {
            let text = std::fs::read_to_string(&path).expect("a source file");
            for start in ["schedule.job(", "schedule.call("].iter().flat_map(|m| text.match_indices(m).map(|(i, _)| i))
            {
                let statement = &text[start..text[start..].find(';').map_or(text.len(), |end| start + end)];
                let statement: String = statement.split_whitespace().collect();
                if !statement.contains("projects-purge") && !statement.contains(".blocking()") {
                    found.push(format!("{}: {statement}", path.display()));
                }
            }
        }
    }
}

#[laravel::test]
async fn the_scheduled_tasks_fit_the_schedulers_pool(app: Application) -> laravel::Result<()> {
    let mut unblocked = Vec::new();
    find_unblocked(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut unblocked);
    assert!(unblocked.is_empty(), "tasks that dispatch or sweep run one after another (.blocking()): {unblocked:#?}");

    let listed = app.command("schedule:list --json").await;
    listed.assert_successful();
    let tasks: Vec<serde_json::Value> = serde_json::from_str(listed.output())?;
    let beside: Vec<(String, Vec<String>)> = tasks
        .iter()
        .filter(|t| alongside(t))
        .map(|t| {
            let e = t["expression"].as_str().expect("an expression");
            (e.to_string(), e.split_whitespace().map(String::from).collect())
        })
        .collect();
    assert!(beside.len() >= 5, "the commands and the purge: {tasks:#?}");
    for (e, fields) in &beside {
        assert!(fields.len() == 5 && fields[2..].iter().all(|f| f == "*"), "only minutes and hours are read: {e}");
    }
    let most = (0..24 * 60)
        .map(|m| beside.iter().filter(|(_, f)| matches(&f[0], m % 60) && matches(&f[1], m / 60)).count())
        .max()
        .unwrap_or(0);
    assert_eq!(most, 1, "one daily task beside the blocking ones at a time: {beside:?}");

    // `schedule:run`'s pool is raised to hold them; another process's is left as it is.
    let mut database = laravel::config().database.clone();
    let mut pool = |had: u32, command: &str| {
        let connection = database.connections.get_mut(&database.default).expect("the default connection");
        connection.max_connections = had;
        let raised = raise(&mut database, ["app".into(), command.into()]);
        (raised, database.connections[&database.default].max_connections)
    };
    assert_eq!(pool(2, "schedule:run"), (Some(2), MIN_POOL));
    assert_eq!(pool(20, "schedule:run"), (None, 20));
    assert_eq!(pool(2, "schedule:work"), (None, 2));
    assert_eq!(pool(2, "queue:work"), (None, 2));
    assert_eq!(pool(2, "serve"), (None, 2));
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        let odd = std::ffi::OsString::from_vec(vec![0xff, 0xfe]);
        assert_eq!(raise(&mut laravel::config().database.clone(), [odd]), None, "an argument that isn't UTF-8");
    }
    assert!(
        app::config::docs_page().contains(&format!("raises it to {MIN_POOL} when lower")),
        "DB_MAX_CONNECTIONS's text"
    );
    Ok(())
}
