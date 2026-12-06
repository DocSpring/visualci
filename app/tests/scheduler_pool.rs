//! The scheduler's database pool holds every task due in one minute (`console::scheduler_pool`): the most tasks the
//! schedule has due together is what it counts, and a scheduler's smaller pool is raised.

use app::console::scheduler_pool::{MIN_POOL, TASKS_AT_ONCE, raise};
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

#[laravel::test]
async fn the_pool_holds_every_task_due_in_one_minute(app: Application) -> laravel::Result<()> {
    let listed = app.command("schedule:list --json").await;
    listed.assert_successful();
    let tasks: Vec<serde_json::Value> = serde_json::from_str(listed.output())?;
    let expressions: Vec<Vec<String>> = tasks
        .iter()
        .map(|t| t["expression"].as_str().expect("an expression").split_whitespace().map(String::from).collect())
        .collect();
    for e in &expressions {
        assert_eq!(e.len(), 5, "{e:?}");
        assert!(e[2..].iter().all(|f| f == "*"), "only minutes and hours are counted: {e:?}");
    }
    let most = (0..24 * 60)
        .map(|m| expressions.iter().filter(|e| matches(&e[0], m % 60) && matches(&e[1], m / 60)).count())
        .max()
        .unwrap_or(0);
    assert_eq!(most, TASKS_AT_ONCE as usize, "{expressions:?}");

    // A scheduler's pool is raised to hold them; another process's is left as it is.
    let mut database = laravel::config().database.clone();
    let mut pool = |had: u32, command: &str| {
        let connection = database.connections.get_mut(&database.default).expect("the default connection");
        connection.max_connections = had;
        let raised = raise(&mut database, ["app".to_string(), command.to_string()]);
        (raised, database.connections[&database.default].max_connections)
    };
    assert_eq!(pool(2, "schedule:work"), (Some(2), MIN_POOL));
    assert_eq!(pool(10, "schedule:run"), (Some(10), MIN_POOL));
    assert_eq!(pool(20, "schedule:work"), (None, 20));
    assert_eq!(pool(2, "queue:work"), (None, 2));
    assert_eq!(pool(2, "serve"), (None, 2));
    assert!(app::config::docs_page().contains(&format!("holds at least {MIN_POOL}")), "DB_MAX_CONNECTIONS's text");
    Ok(())
}
