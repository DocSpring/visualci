//! The scheduler's database pool (`console::scheduler_pool`): the tasks that dispatch a job, and the builds sweep, run
//! one after another; the daily tasks beside them never fall due together; and `schedule:run`'s smaller pool is raised.

use app::console::scheduler_pool::{ACQUIRE_TIMEOUT, MIN_POOL, raise};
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

/// The daily tasks that run beside the blocking ones: the commands, and the projects purge.
fn daily_alongside(task: &serde_json::Value) -> bool {
    task["command"].as_str().is_some_and(|c| c.starts_with("app ")) || task["description"] == "projects-purge"
}

/// The tasks that run beside the blocking ones, as their statements name them.
const ALONGSIDE: [&str; 2] = ["\"projects-purge\"", "\"builds-sweep\""];

/// Every `schedule.job(` and `schedule.call(` statement in `app/src`, but those [`ALONGSIDE`]: how many there are,
/// and those without `.blocking()`.
fn find_blocking(dir: &std::path::Path, found: &mut usize, unblocked: &mut Vec<String>) {
    for entry in std::fs::read_dir(dir).expect("app/src") {
        let path = entry.expect("an entry").path();
        if path.is_dir() {
            find_blocking(&path, found, unblocked);
        } else if path.extension().is_some_and(|e| e == "rs") {
            let text = std::fs::read_to_string(&path).expect("a source file");
            for start in ["schedule.job(", "schedule.call("].iter().flat_map(|m| text.match_indices(m).map(|(i, _)| i))
            {
                let statement = &text[start..text[start..].find(';').map_or(text.len(), |end| start + end)];
                let statement: String = statement.split_whitespace().collect();
                if ALONGSIDE.iter().any(|name| statement.contains(&format!(".name({name})"))) {
                    continue;
                }
                *found += 1;
                if !statement.contains(".blocking()") {
                    unblocked.push(format!("{}: {statement}", path.display()));
                }
            }
        }
    }
}

#[laravel::test]
async fn the_scheduled_tasks_fit_the_schedulers_pool(app: Application) -> laravel::Result<()> {
    let (mut found, mut unblocked) = (0, Vec::new());
    find_blocking(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut found, &mut unblocked);
    assert!(unblocked.is_empty(), "tasks that dispatch run one after another (.blocking()): {unblocked:#?}");

    let listed = app.command("schedule:list --json").await;
    listed.assert_successful();
    let tasks: Vec<serde_json::Value> = serde_json::from_str(listed.output())?;
    // Every task is a daily one beside them, the builds sweep, or one the scan found: none registered where it can't
    // see it.
    let others = tasks.iter().filter(|t| !daily_alongside(t) && t["description"] != "builds-sweep").count();
    assert_eq!(others, found, "the scan found every blocking task: {tasks:#?}");
    let beside: Vec<(String, Vec<String>)> = tasks
        .iter()
        .filter(|t| daily_alongside(t))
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
    // `schedule:run` and the workers wait longer for a connection than the web's 5 seconds; another process keeps its
    // wait.
    let wait = |had: u64, command: &str| {
        let mut database = laravel::config().database.clone();
        let connection = database.connections.get_mut(&database.default).expect("the default connection");
        connection.acquire_timeout = std::time::Duration::from_secs(had).into();
        raise(&mut database, ["app".into(), command.into()]);
        *database.connections[&database.default].acquire_timeout
    };
    assert_eq!(wait(5, "schedule:run"), ACQUIRE_TIMEOUT);
    assert_eq!(wait(60, "schedule:run"), std::time::Duration::from_secs(60), "a longer wait is kept");
    assert_eq!(wait(5, "queue:work"), ACQUIRE_TIMEOUT, "a worker's jobs connect afresh too");
    assert_eq!(wait(5, "serve"), std::time::Duration::from_secs(5));
    assert_eq!(wait(5, "schedule:work"), std::time::Duration::from_secs(5));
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
