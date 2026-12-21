//! Who can reach each linked GitHub repository, for the hourly sync ([`super::sync`]) and the rechecks webhooks queue
//! ([`super::webhooks::RecheckAccess`]).
//!
//! GitHub's answer for each repository (its path and its collaborators, through the installation linked to it) is kept
//! in `repository_reach`, so a run asks only about the repositories that are due, and stops starting new ones at a
//! deadline: hundreds of linked repositories, two calls each, don't fit in a job's minute (VISUALCI-PROD-SERVER-B).
//! Repositories never answered come first, then those a webhook marked stale (a collaborator, team or organization
//! member changed), then, in the hourly sync, answers over an hour old, oldest first. The rest is read from the
//! stored answers. A repository with no answer at all would take everyone's access through it away, so nobody's
//! access is applied until every linked repository has one ([`Reach::unanswered`]).

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use laravel::db;

use super::github_app;
use super::{ForgeKind, Permission, Repository};
use crate::config::GithubApp;

/// Who can reach each linked GitHub repository, from GitHub's latest answer for each.
#[derive(Debug, Default)]
pub struct Reach {
    /// GitHub user ID -> the repositories they're a collaborator on, with their permission.
    pub people: HashMap<String, Vec<(Repository, Permission)>>,
    /// GitHub repository ID -> GitHub user ID -> permission. A repository the App can't see any more has no entry.
    pub repositories: HashMap<String, HashMap<String, Permission>>,
    /// (GitHub repository ID, installation) -> its `owner/name` now, which the hourly sync gives that installation's
    /// links whose URL went stale. Only repositories asked about in this run (a stored path may be older than a
    /// rename a webhook applied since) whose collaborators the installation could list.
    pub paths: HashMap<(String, String), String>,
    /// Every linked project as it was read before GitHub was asked.
    pub links: Vec<Link>,
    /// Linked repositories GitHub has never answered for, which the run had no time left to ask about: until they
    /// have an answer, nobody's access is applied.
    pub unanswered: usize,
    /// Repositories due to be asked about that the run had no time left for (the unanswered among them): the next
    /// run carries on.
    pub behind: usize,
    /// GitHub repository IDs whose answer is past [`HARD_MAX_AGE`]: they grant nobody anything, and unlink nothing.
    pub expired: HashSet<String>,
    /// The first error GitHub answered with for a repository (other than a rate limit, which fails the run) that is
    /// worth reporting ([`worth_reporting`]): the others were still asked about, and that repository's stored answer
    /// stands until it's too old.
    pub failed: Option<laravel::Error>,
}

/// A linked project's repository, installation and URL when [`reach`] read them.
#[derive(Debug)]
pub struct Link {
    pub project_id: i64,
    pub repository_id: String,
    pub installation: String,
    pub url: Option<String>,
}

/// Which stored answers a run asks GitHub about again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refresh {
    /// Those a webhook marked stale, and those over [`MAX_AGE`] old (the hourly sync).
    Due,
    /// Only those a webhook marked stale (a recheck a webhook queued).
    Stale,
}

/// How old an answer the hourly sync still uses without asking again.
pub const MAX_AGE: Duration = Duration::from_secs(3600);

/// How old a stored answer may be and still grant anyone access. Past it (GitHub kept failing for the repository, or
/// runs had no time left for it) the repository grants nobody anything until GitHub answers again: access fails
/// closed. Its links aren't unlinked for it, which needs an answer saying the linker lost access.
pub const HARD_MAX_AGE: Duration = Duration::from_secs(6 * 3600);

/// How old a stored answer is when GitHub failing for its repository is reported: the hourly sync asks again once an
/// answer is [`MAX_AGE`] old, so by now GitHub failed for it on two runs in a row, and [`HARD_MAX_AGE`] is hours off.
pub const REPORT_AGE: Duration = Duration::from_secs(2 * 3600);

/// How long [`reach`] waits before asking again about a repository GitHub failed to answer for for a moment.
const RETRY_WAIT: Duration = Duration::from_secs(1);

/// Whether GitHub failing like this is likely gone a moment later: no answer at all (the connection failed, dropped
/// or timed out), or a 5xx (VISUALCI-PROD-SERVER-Y: one 502 on `GET /repositories/{id}`).
fn transient(e: &laravel::Error) -> bool {
    use laravel::http::client::Error;
    if e.chain().any(|cause| matches!(cause.downcast_ref::<Error>(), Some(Error::Connection(_)))) {
        return true;
    }
    let e = e.to_string();
    e.starts_with("GitHub: ") && e.split(": HTTP ").nth(1).is_some_and(|status| status.starts_with('5'))
}

/// Whether GitHub failing for a repository whose stored answer is `age` seconds old (`None`: it has none) is reported
/// in [`Reach::failed`], which fails the run and its heartbeat. A transient failure ([`transient`]) isn't, until the
/// answer is [`REPORT_AGE`] old; a repository never answered is, since nobody's access is applied without it.
fn worth_reporting(e: &laravel::Error, age: Option<i64>) -> bool {
    let report_age = i64::try_from(REPORT_AGE.as_secs()).unwrap_or(i64::MAX);
    !transient(e) || age.is_none_or(|age| age >= report_age)
}

/// How many repositories [`reach`] asks GitHub about at once: well inside its secondary rate limit on concurrent
/// requests.
const REACH_CALLS: usize = 6;

/// One stored answer: the repository's path and collaborators, `None` when the installation can't see it or can't
/// list its collaborators.
type Answer = Option<(String, Vec<(String, Permission)>)>;

/// Who can reach each linked repository: GitHub is asked about those due (see the module), [`REACH_CALLS`] at a time,
/// starting none after `until`, and each answer is stored as it comes; the rest come from the stored answers. One
/// installation token per installation asked about, each repository's path looked up by GitHub's ID so a rename can't
/// mislead it. A repository the installation can't see any more, or whose collaborators it can't list (403 or 404),
/// gives nobody anything.
///
/// # Errors
/// When GitHub's rate limit is low (the answers already stored are kept), or on a database error. GitHub failing for
/// a repository otherwise is in [`Reach::failed`].
pub async fn reach(app: &GithubApp, until: Instant, refresh: Refresh) -> laravel::Result<Reach> {
    use futures_util::{StreamExt, TryStreamExt};
    // Each link's URL as it is before GitHub is asked, so the sync only replaces a URL nothing changed meanwhile
    let rows = db::query!(
        "SELECT id, repository_id, forge_installation, repository_url FROM projects \
         WHERE forge = 'github' AND repository_id IS NOT NULL AND forge_installation IS NOT NULL AND deleted_at IS NULL \
         ORDER BY repository_id, forge_installation, id"
    )
    .select()
    .await?;
    let mut reach = Reach::default();
    let mut pairs: Vec<(String, String)> = Vec::new();
    for r in rows {
        let link = Link {
            project_id: r.try_get("id")?,
            repository_id: r.try_get("repository_id")?,
            installation: r.try_get("forge_installation")?,
            url: r.try_get("repository_url")?,
        };
        let pair = (link.repository_id.clone(), link.installation.clone());
        if pairs.last() != Some(&pair) {
            pairs.push(pair);
        }
        reach.links.push(link);
    }
    let mut stored = stored().await?;
    // Never answered, then marked stale, then (hourly) the oldest answers past MAX_AGE
    let max_age = i64::try_from(MAX_AGE.as_secs()).unwrap_or(i64::MAX);
    let mut due: Vec<(u8, i64, &(String, String))> = pairs
        .iter()
        .filter_map(|pair| match stored.get(pair) {
            None => Some((0, 0, pair)),
            Some(s) if s.stale => Some((1, s.age, pair)),
            Some(s) if refresh == Refresh::Due && s.age >= max_age => Some((2, -s.age, pair)),
            Some(_) => None,
        })
        .collect();
    due.sort();
    let mut tokens: HashMap<String, String> = HashMap::new();
    let mut asks = Vec::new();
    for (_, _, pair @ (repository_id, installation)) in &due {
        if Instant::now() >= until {
            break;
        }
        if !tokens.contains_key(installation) {
            tokens.insert(installation.clone(), github_app::installation_token(app, installation).await?);
        }
        let age = stored.get(*pair).map(|s| s.age);
        asks.push((repository_id.clone(), installation.clone(), tokens[installation].clone(), age));
    }
    // A rate limit stops the run (the next one carries on); another failure is the repository's alone, whose stored
    // answer stands until it's too old ([`HARD_MAX_AGE`]). A transient one is asked again once, and reported only
    // when it goes on ([`worth_reporting`])
    let answers: Vec<_> =
        futures_util::stream::iter(asks.into_iter().map(|(repository_id, installation, token, age)| async move {
            if Instant::now() >= until {
                return Ok(None);
            }
            let mut asked: Option<String> = db::query!("SELECT clock_timestamp()::text").scalar().await?;
            let mut answer = ask(&token, &repository_id).await;
            if answer.as_ref().is_err_and(transient) && Instant::now() + RETRY_WAIT < until {
                tokio::time::sleep(RETRY_WAIT).await;
                asked = db::query!("SELECT clock_timestamp()::text").scalar().await?;
                answer = ask(&token, &repository_id).await;
            }
            let answer = match answer {
                Ok(answer) => answer,
                Err(e) if github_app::rate_limited(&e) => return Err(e),
                Err(e) if worth_reporting(&e, age) => {
                    tracing::error!(repository_id, installation, error = %e, "GitHub didn't answer for a repository");
                    return Ok(Some(Err((repository_id, installation, Some(e)))));
                }
                Err(e) => {
                    tracing::warn!(
                        repository_id,
                        installation,
                        age,
                        error = %e,
                        "GitHub didn't answer for a repository for a moment; its stored answer stands"
                    );
                    return Ok(Some(Err((repository_id, installation, None))));
                }
            };
            save(&repository_id, &installation, &answer, asked).await?;
            Ok::<_, laravel::Error>(Some(Ok((repository_id, installation, answer))))
        }))
        .buffered(REACH_CALLS)
        .try_collect()
        .await?;
    // Answered, or asked about and failed: either way not left for lack of time
    let mut fresh = HashSet::new();
    let mut tried = HashSet::new();
    for answer in answers.into_iter().flatten() {
        let (repository_id, installation, answer) = match answer {
            Ok(answer) => answer,
            Err((repository_id, installation, e)) => {
                if let Some(e) = e {
                    reach.failed.get_or_insert(e);
                }
                tried.insert((repository_id, installation));
                continue;
            }
        };
        if let Some((path, _)) = &answer {
            reach.paths.insert((repository_id.clone(), installation.clone()), path.clone());
        }
        let pair = (repository_id, installation);
        stored.insert(pair.clone(), Stored { answer, stale: false, age: 0 });
        fresh.insert(pair);
    }
    reach.behind = due.iter().filter(|(_, _, pair)| !fresh.contains(*pair) && !tried.contains(*pair)).count();
    if reach.behind > 0 {
        tracing::info!(
            behind = reach.behind,
            "out of time to ask GitHub about every repository due; the next run carries on"
        );
    }
    let hard_max_age = i64::try_from(HARD_MAX_AGE.as_secs()).unwrap_or(i64::MAX);
    for pair in &pairs {
        let Some(s) = stored.get(pair) else {
            reach.unanswered += 1;
            continue;
        };
        // A repository this installation can read the name of but not the collaborators (a public one transferred to
        // an account it doesn't cover) is unseen: its links are unlinked, and its new path isn't followed, so no
        // project is pointed at an owner its installation doesn't cover
        if s.age >= hard_max_age {
            tracing::warn!(
                repository_id = pair.0,
                installation = pair.1,
                age = s.age,
                "its answer is too old to grant access"
            );
            reach.expired.insert(pair.0.clone());
            continue;
        }
        let Some((path, collaborators)) = &s.answer else { continue };
        let Some(repository) = Repository::parse(path) else { continue };
        let repository = repository.with_id(Some(pair.0.clone()));
        let people = reach.repositories.entry(pair.0.clone()).or_default();
        for (person, permission) in collaborators {
            people.insert(person.clone(), *permission);
            reach.people.entry(person.clone()).or_default().push((repository.clone(), *permission));
        }
    }
    // Answers for links that are gone
    db::query!(
        "DELETE FROM repository_reach r WHERE NOT EXISTS (SELECT 1 FROM projects p WHERE p.forge = 'github' \
           AND p.repository_id = r.repository_id AND p.forge_installation = r.installation AND p.deleted_at IS NULL)"
    )
    .delete()
    .await?;
    Ok(reach)
}

/// Who can reach each linked repository from the stored answers alone, with no GitHub call (an answer past
/// [`HARD_MAX_AGE`] grants nothing): for a run that can't ask GitHub.
///
/// # Errors
/// On a database error.
pub async fn stored_reach() -> laravel::Result<Reach> {
    // Out of time before the first question: no installation token is asked for either
    let no_app = GithubApp { app_id: None, private_key_base64: None, webhook_secret: None };
    reach(&no_app, Instant::now(), Refresh::Stale).await
}

/// A repository's path and collaborators, from GitHub.
async fn ask(token: &str, repository_id: &str) -> laravel::Result<Answer> {
    let Some(path) = github_app::repository_path(token, repository_id).await? else { return Ok(None) };
    let Some(repository) = Repository::parse(&path) else { return Ok(None) };
    // By ID, as the path was looked up
    let repository = repository.with_id(Some(repository_id.to_string()));
    let Some(collaborators) = github_app::collaborators(token, &repository.github_api_path()).await? else {
        tracing::info!(repository_id, "the installation can't list its collaborators: unseen");
        return Ok(None);
    };
    Ok(Some((path, collaborators)))
}

/// A stored answer, and how it stands.
struct Stored {
    answer: Answer,
    stale: bool,
    /// Seconds since GitHub gave it.
    age: i64,
}

/// Every stored answer, by (repository ID, installation).
async fn stored() -> laravel::Result<HashMap<(String, String), Stored>> {
    let rows = db::query!(
        "SELECT repository_id, installation, path, collaborators::text AS collaborators, stale_at IS NOT NULL AS stale, \
           extract(epoch FROM now() - checked_at)::bigint AS age FROM repository_reach"
    )
    .select()
    .await?;
    let mut out = HashMap::new();
    for r in rows {
        let (path, collaborators): (Option<String>, Option<String>) = (r.try_get("path")?, r.try_get("collaborators")?);
        let answer = match (path, collaborators) {
            (Some(path), Some(list)) => {
                let list: Vec<(String, String)> = serde_json::from_str(&list)?;
                Some((path, list.into_iter().filter_map(|(id, p)| Some((id, Permission::parse(&p)?))).collect()))
            }
            _ => None,
        };
        out.insert(
            (r.try_get("repository_id")?, r.try_get("installation")?),
            Stored { answer, stale: r.try_get("stale")?, age: r.try_get("age")? },
        );
    }
    Ok(out)
}

/// Store GitHub's answer for a repository. A webhook that marked it stale after the question was asked keeps it
/// stale: the answer may predate the change.
async fn save(repository_id: &str, installation: &str, answer: &Answer, asked: Option<String>) -> laravel::Result<()> {
    let (path, collaborators) = match answer {
        Some((path, list)) => (
            Some(path.clone()),
            Some(serde_json::to_string(&list.iter().map(|(id, p)| (id, p.as_str())).collect::<Vec<_>>())?),
        ),
        None => (None, None),
    };
    db::query!(
        "INSERT INTO repository_reach (repository_id, installation, path, collaborators, checked_at) \
         VALUES ({repository_id}, {installation}, {path}, {collaborators}::jsonb, now()) \
         ON CONFLICT (repository_id, installation) DO UPDATE SET path = excluded.path, \
           collaborators = excluded.collaborators, checked_at = excluded.checked_at, \
           stale_at = CASE WHEN repository_reach.stale_at > {asked}::timestamptz THEN repository_reach.stale_at END"
    )
    .insert()
    .await?;
    Ok(())
}

/// A webhook said who can reach a repository (`repository_id`, through `installation` or any), or any repository
/// through an installation, may have changed: the next run asks GitHub about them first, before applying anyone's
/// access.
///
/// # Errors
/// On a database error.
pub async fn mark_stale(installation: Option<&str>, repository_id: Option<&str>) -> laravel::Result<()> {
    if installation.is_none() && repository_id.is_none() {
        return Ok(());
    }
    db::query!(
        "UPDATE repository_reach SET stale_at = clock_timestamp() \
         WHERE ({installation}::text IS NULL OR installation = {installation}) \
           AND ({repository_id}::text IS NULL OR repository_id = {repository_id})"
    )
    .update()
    .await?;
    Ok(())
}

/// GitHub user IDs of these people, where they have one.
async fn github_ids(user_ids: &[i64]) -> laravel::Result<HashMap<i64, String>> {
    let mut ids = HashMap::new();
    for &user_id in user_ids {
        if let Some(id) = db::query!(
            "SELECT forge_user_id FROM identities WHERE user_id = {user_id} AND forge = 'github' AND site = '' \
             ORDER BY id LIMIT 1"
        )
        .scalar::<String>()
        .await?
        {
            ids.insert(user_id, id);
        }
    }
    Ok(ids)
}

/// Apply what `reach` found to these people's memberships, as a sign-in does (`auth::memberships::apply`). Returns
/// how many changed; nothing changes while a linked repository has no answer yet ([`Reach::unanswered`]).
///
/// # Errors
/// On a database error.
pub async fn apply_reach(reach: &Reach, user_ids: &[i64]) -> laravel::Result<usize> {
    if reach.unanswered > 0 {
        tracing::info!(
            unanswered = reach.unanswered,
            "not every linked repository has an answer yet: nobody's access changes"
        );
        return Ok(0);
    }
    let mut changed = 0;
    for (user_id, github_id) in github_ids(user_ids).await? {
        let list = reach.people.get(&github_id).cloned().unwrap_or_default();
        changed += crate::auth::memberships::apply(user_id, ForgeKind::Github, "", &list).await?;
    }
    Ok(changed)
}

/// How long a recheck a webhook queued spends asking GitHub: its job has a minute.
const RECHECK_FOR: Duration = Duration::from_secs(30);

/// Recheck people's memberships through the App: [`reach`] (asking about only the repositories never answered or
/// marked stale), then [`apply_reach`], even when GitHub failed for some repository (its stored answer stands until
/// it's too old), which is then the error. Returns how many changed, and whether repositories were left to ask about, for
/// another recheck to carry on with.
///
/// # Errors
/// When GitHub can't answer for some repository (or its rate limit is low), or on a database error.
pub async fn recheck(app: &GithubApp, user_ids: &[i64]) -> laravel::Result<(usize, bool)> {
    if github_ids(user_ids).await?.is_empty() {
        return Ok((0, false));
    }
    let mut reach = reach(app, Instant::now() + RECHECK_FOR, Refresh::Stale).await?;
    let changed = apply_reach(&reach, user_ids).await?;
    match reach.failed.take() {
        Some(e) => Err(e),
        None => Ok((changed, reach.behind > 0)),
    }
}
