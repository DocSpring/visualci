//! Manifest and group hashes for large suites (sc-8868).
//!
//! A client with many snapshots sends, before any files, a hash over its whole run (the manifest) and one hash per
//! group of names (`visualci_core::manifest`). The server computes the same hashes for the build's baseline from its
//! own stored snapshot rows (`baselines::resolve`), never from anything a client claims, and answers which groups
//! match. The client then sends only the changed groups' files. While the build processes, the snapshots of matched
//! groups (or all of them, when the whole manifest matched) are carried forward from their baselines, as a subset
//! build's are, so every later reader (baselines, review, the gallery) sees a full build.
//!
//! A group whose snapshots are all the same as their baselines, held together in one earlier build, isn't stored
//! again: the build records that group as sourced from that build (`build_groups.source_build_id`), and
//! `effective_snapshots` reads its rows from there. Carried groups are sourced before any row is written, and after
//! comparison every unchanged group of a CI build is (its own rows are deleted), whichever client sent it.
//!
//! Billing: a matched group is one credit (`CREDITS_PER_GROUP_CHECK`) instead of one per snapshot, and a whole-manifest
//! match is one credit for the build; changed groups' snapshots are charged as usual.

use std::collections::{BTreeMap, HashMap, HashSet};

use loco_rs::prelude::*;
use sea_orm::{ConnectionTrait, DbBackend, Statement};
use visualci_core::manifest::{self, Entry, Grouping};

use super::{baselines, builds, projects, snapshots};

/// A group as a client sends it.
#[derive(Clone, Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroupParam {
    pub key: String,
    pub hash: String,
    pub count: i32,
}

/// What a build said about its groups.
#[derive(Clone, Debug, Default, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckParams {
    /// The hash of every snapshot the run has (`manifest::manifest_hash`).
    #[serde(default)]
    pub manifest_hash: Option<String>,
    /// `manifest::Grouping`: absent for the default (all but the last two segments), else the leading segments kept.
    #[serde(default)]
    pub group_depth: Option<i32>,
    #[serde(default)]
    pub groups: Vec<GroupParam>,
    /// The shard sending these groups, for a sharded build: groups must not span shards.
    #[serde(default)]
    pub shard: Option<i32>,
}

/// The server's answer.
#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct Checked {
    /// The whole manifest matched this build's: nothing needs sending.
    pub same_as_build: Option<i32>,
    /// Groups whose files the client must send.
    pub changed: Vec<String>,
    /// Groups carried forward from their baselines.
    pub unchanged: Vec<String>,
}

/// The grouping a build used.
#[must_use]
pub fn grouping(depth: Option<i32>) -> Grouping {
    match depth {
        Some(n) if n > 0 => Grouping::Depth(n as usize),
        _ => Grouping::AllButLastTwo,
    }
}

/// A stored snapshot as a manifest entry: the same fields, normalized the same way, as the CLI hashes.
#[must_use]
pub fn entry_of(s: &snapshots::Model) -> Entry {
    Entry {
        name: s.name.clone(),
        platform: s.platform.clone(),
        kind: s.kind.clone(),
        fingerprint: s.source_fingerprint.clone(),
        format: s.format.clone(),
        engine: s.engine.clone(),
        threshold: s.threshold,
        ignore_anti_aliasing: s.ignore_anti_aliasing,
        ignore: s.ignore_rules.clone(),
    }
}

/// Compare a build's manifest and groups with its baseline's, record them, and say which groups the client must
/// send. A group can be recorded once per build: a second shard naming a group another already sent is refused.
///
/// # Errors
/// `Message` for a build that isn't receiving any more, a bad group, or a group another shard sent; else on a database
/// error.
pub async fn check(
    db: &DatabaseConnection,
    build: &builds::Model,
    project: &projects::Model,
    params: &CheckParams,
) -> ModelResult<Checked> {
    if build.state != "receiving" {
        return Err(ModelError::Message("the build isn't receiving snapshots any more".into()));
    }
    if params.groups.len() > 100_000 {
        return Err(ModelError::Message("at most 100000 groups".into()));
    }
    if build.group_depth.is_some() && build.group_depth != params.group_depth {
        return Err(ModelError::Message("every shard must group names the same way (group_depth)".into()));
    }
    let grouping = grouping(params.group_depth);
    // The baseline's side, from the server's own rows: each snapshot's approved version.
    let (resolved, anchor) = baselines::resolve(db, build, project).await?;
    let entries: Vec<Entry> = resolved
        .values()
        .map(|r| &r.snapshot)
        .filter(|s| s.platform != snapshots::CONFIG_PLATFORM)
        .map(entry_of)
        .collect();
    let mut baseline_groups: HashMap<String, String> = HashMap::new();
    for g in manifest::groups(&entries, grouping) {
        baseline_groups.insert(g.key, g.hash);
    }
    let manifest_matched = !entries.is_empty()
        && params.manifest_hash.as_deref() == Some(manifest::manifest_hash(&entries).as_str())
        && anchor.is_some();

    let mut out = Checked::default();
    let mut rows: BTreeMap<String, (String, i32, bool)> = BTreeMap::new();
    if manifest_matched {
        out.same_as_build = anchor.as_ref().map(|a| a.number);
        // Every baseline group is unchanged: recorded from the server's own side.
        for g in manifest::groups(&entries, grouping) {
            out.unchanged.push(g.key.clone());
            rows.insert(g.key, (g.hash, g.count as i32, true));
        }
    } else {
        let mut seen = HashSet::new();
        for g in &params.groups {
            if !seen.insert(g.key.clone()) {
                return Err(ModelError::Message(format!("group {:?} is listed twice", g.key)));
            }
            if g.key.len() > 1000 || g.hash.len() > 200 || g.count < 0 {
                return Err(ModelError::Message(format!("group {:?} isn't valid", g.key)));
            }
            // A group matches only when the server's own baseline rows give the same hash; a claimed hash with no
            // baseline behind it is a changed group.
            let unchanged = baseline_groups.get(&g.key).is_some_and(|h| *h == g.hash);
            if unchanged {
                out.unchanged.push(g.key.clone());
            } else {
                out.changed.push(g.key.clone());
            }
            rows.insert(g.key.clone(), (g.hash.clone(), g.count, unchanged));
        }
    }

    let txn = db.begin().await?;
    for (key, (hash, count, unchanged)) in &rows {
        let inserted = txn
            .execute_raw(Statement::from_sql_and_values(
                DbBackend::Postgres,
                "INSERT INTO build_groups (build_id, key, hash, snapshot_count, matched, shard) \
                 VALUES ($1, $2, $3, $4, $5, $6) ON CONFLICT (build_id, key) DO NOTHING",
                [
                    build.id.into(),
                    key.clone().into(),
                    hash.clone().into(),
                    (*count).into(),
                    (*unchanged).into(),
                    params.shard.into(),
                ],
            ))
            .await?
            .rows_affected();
        if inserted == 0 {
            txn.rollback().await?;
            return Err(ModelError::Message(format!(
                "group {key:?} was already sent for this build (by another shard?): groups can't span shards; group by \
                 a deeper prefix (group_depth) or keep each group's snapshots in one shard"
            )));
        }
    }
    txn.execute_raw(Statement::from_sql_and_values(
        DbBackend::Postgres,
        // A build that listed its groups has said what it holds: one whose groups all matched sends no files, and
        // isn't an empty build.
        "UPDATE builds SET group_depth = $2, allow_empty = true, \
           manifest_same_as_build_id = CASE WHEN $3 THEN $4 ELSE manifest_same_as_build_id END, updated_at = now() \
         WHERE id = $1",
        [build.id.into(), params.group_depth.into(), manifest_matched.into(), anchor.as_ref().map(|a| a.id).into()],
    ))
    .await?;
    txn.commit().await?;
    Ok(out)
}

/// Which baseline snapshots processing carries forward into a build besides a subset build's: all of them after a
/// whole-manifest match, else those in the groups that matched.
pub enum Carry {
    Nothing,
    All,
    Groups(Grouping, HashSet<String>),
}

impl Carry {
    #[must_use]
    pub fn covers(&self, name: &str) -> bool {
        match self {
            Self::Nothing => false,
            Self::All => true,
            Self::Groups(grouping, keys) => keys.contains(&grouping.key(name)),
        }
    }
}

/// A build's carry rule.
///
/// # Errors
/// On a database error.
pub async fn carry(db: &impl ConnectionTrait, build: &builds::Model) -> ModelResult<Carry> {
    if build.manifest_same_as_build_id.is_some() {
        return Ok(Carry::All);
    }
    let rows = db
        .query_all_raw(Statement::from_sql_and_values(
            DbBackend::Postgres,
            "SELECT key FROM build_groups WHERE build_id = $1 AND matched",
            [build.id.into()],
        ))
        .await?;
    if rows.is_empty() {
        return Ok(Carry::Nothing);
    }
    let keys = rows.iter().filter_map(|r| r.try_get::<String>("", "key").ok()).collect();
    Ok(Carry::Groups(grouping(build.group_depth), keys))
}

/// Group checks to charge: one for a whole-manifest match, else one per matched group.
///
/// # Errors
/// On a database error.
pub async fn checks(db: &impl ConnectionTrait, build: &builds::Model) -> ModelResult<i64> {
    if build.manifest_same_as_build_id.is_some() {
        return Ok(1);
    }
    let row = db
        .query_one_raw(Statement::from_sql_and_values(
            DbBackend::Postgres,
            "SELECT COUNT(*)::BIGINT AS n FROM build_groups WHERE build_id = $1 AND matched",
            [build.id.into()],
        ))
        .await?;
    Ok(row.and_then(|r| r.try_get("", "n").ok()).unwrap_or(0))
}

/// A build's groups for the UI and `get_build`: how many matched (with their snapshot count) and the build they're
/// the same as, and the changed ones.
///
/// # Errors
/// On a database error.
pub async fn summary(db: &impl ConnectionTrait, build: &builds::Model) -> ModelResult<Option<serde_json::Value>> {
    let rows = db
        .query_all_raw(Statement::from_sql_and_values(
            DbBackend::Postgres,
            "SELECT key, snapshot_count, matched FROM build_groups WHERE build_id = $1 AND matched IS NOT NULL ORDER BY key",
            [build.id.into()],
        ))
        .await?;
    if rows.is_empty() {
        return Ok(None);
    }
    let (mut unchanged, mut snapshots_unchanged, mut changed) = (Vec::new(), 0i64, Vec::new());
    for r in &rows {
        let key: String = r.try_get("", "key")?;
        let count: i32 = r.try_get("", "snapshot_count")?;
        if r.try_get::<bool>("", "matched")? {
            snapshots_unchanged += i64::from(count);
            unchanged.push(key);
        } else {
            changed.push(key);
        }
    }
    let same_as = match build.manifest_same_as_build_id.or(build.base_build_id) {
        Some(id) => builds::Model::find_by_id(db, id).await.ok().map(|b| b.number),
        None => None,
    };
    Ok(Some(serde_json::json!({
        "manifest_matched": build.manifest_same_as_build_id.is_some(),
        "unchanged_groups": unchanged.len(),
        "unchanged_snapshots": snapshots_unchanged,
        "same_as_build": same_as,
        "changed_groups": changed,
        "unchanged_group_keys": unchanged,
    })))
}

/// Whether a snapshot holds the same content, with the same settings, as another: the one can stand for the other.
#[must_use]
pub fn same_content(a: &snapshots::Model, b: &snapshots::Model) -> bool {
    a.name == b.name
        && a.platform == b.platform
        && a.kind == b.kind
        && a.format == b.format
        && a.source_fingerprint == b.source_fingerprint
        && a.render_id == b.render_id
        && a.engine == b.engine
        && a.threshold == b.threshold
        && a.ignore_anti_aliasing == b.ignore_anti_aliasing
        && a.ignore_rules == b.ignore_rules
        && a.environment == b.environment
        && a.meta == b.meta
}

/// A group a build could read from an earlier build instead of storing it.
pub struct Candidate {
    /// Its snapshots' baselines: the rows that would stand for them.
    pub base_ids: Vec<i64>,
    /// Its manifest hash (`manifest::groups`), for the record.
    pub hash: String,
}

/// Of these groups, the ones one earlier build holds exactly (the same group key, every baseline its own row, and no
/// other row of the group there), with that build.
///
/// # Errors
/// On a database error.
pub async fn holders(
    db: &impl ConnectionTrait,
    candidates: &BTreeMap<String, Candidate>,
) -> ModelResult<BTreeMap<String, i64>> {
    let (mut keys, mut ids) = (Vec::new(), Vec::new());
    for (key, c) in candidates {
        for id in &c.base_ids {
            keys.push(key.clone());
            ids.push(*id);
        }
    }
    if keys.is_empty() {
        return Ok(BTreeMap::new());
    }
    let rows = db
        .query_all_raw(Statement::from_sql_and_values(
            DbBackend::Postgres,
            "WITH wanted AS (SELECT * FROM UNNEST($1::text[], $2::bigint[]) AS w(key, base_id)), \
             found AS ( \
               SELECT w.key, MIN(b.build_id) AS holder, COUNT(*) AS n FROM wanted w \
               LEFT JOIN snapshots b ON b.id = w.base_id \
               GROUP BY w.key \
               HAVING bool_and(b.id IS NOT NULL AND b.group_key = w.key AND b.platform <> 'visualci') \
                 AND COUNT(DISTINCT b.build_id) = 1) \
             SELECT f.key, f.holder FROM found f \
             WHERE (SELECT COUNT(*) FROM snapshots h WHERE h.build_id = f.holder AND h.group_key = f.key \
                      AND h.platform <> 'visualci') = f.n \
               AND NOT EXISTS (SELECT 1 FROM snapshots h WHERE h.build_id = f.holder AND h.group_key = f.key \
                      AND h.state IN ('pending', 'failed', 'removed'))",
            [keys.into(), ids.into()],
        ))
        .await?;
    let mut out = BTreeMap::new();
    for r in rows {
        out.insert(r.try_get::<String>("", "key")?, r.try_get::<i64>("", "holder")?);
    }
    Ok(out)
}

/// Record groups as read from their holders. A group the client checked keeps its check.
///
/// # Errors
/// On a database error.
pub async fn record_sources(
    db: &impl ConnectionTrait,
    build_id: i64,
    candidates: &BTreeMap<String, Candidate>,
    sources: &BTreeMap<String, i64>,
) -> ModelResult<()> {
    for (key, holder) in sources {
        let Some(c) = candidates.get(key) else { continue };
        db.execute_raw(Statement::from_sql_and_values(
            DbBackend::Postgres,
            "INSERT INTO build_groups (build_id, key, hash, snapshot_count, source_build_id) VALUES ($1, $2, $3, $4, $5) \
             ON CONFLICT (build_id, key) DO UPDATE SET source_build_id = EXCLUDED.source_build_id",
            [
                build_id.into(),
                key.clone().into(),
                c.hash.clone().into(),
                i32::try_from(c.base_ids.len()).unwrap_or(i32::MAX).into(),
                (*holder).into(),
            ],
        ))
        .await?;
    }
    Ok(())
}

/// After comparison: read every group of a CI build whose snapshots are all unchanged, and the same as their
/// baselines, from the build that holds those baselines, and delete the build's own rows of it. Returns how many
/// rows that saved.
///
/// # Errors
/// On a database error.
pub async fn source_unchanged(db: &DatabaseConnection, build: &builds::Model) -> ModelResult<u64> {
    if build.mode != "ci" {
        return Ok(0);
    }
    let own = snapshots::Entity::find().filter(snapshots::snapshots::Column::BuildId.eq(build.id)).all(db).await?;
    let base_ids: Vec<i64> = own.iter().filter_map(|s| s.base_snapshot_id).collect();
    let mut bases: HashMap<i64, snapshots::Model> = HashMap::new();
    for chunk in base_ids.chunks(1000) {
        for b in
            snapshots::Entity::find().filter(snapshots::snapshots::Column::Id.is_in(chunk.to_vec())).all(db).await?
        {
            bases.insert(b.id, b);
        }
    }
    let mut by_key: BTreeMap<String, Vec<&snapshots::Model>> = BTreeMap::new();
    for s in &own {
        by_key.entry(s.group_key.clone()).or_default().push(s);
    }
    let grouping = grouping(build.group_depth);
    let mut candidates = BTreeMap::new();
    for (key, list) in by_key {
        let fits = |s: &&snapshots::Model| {
            !s.is_config_item()
                && s.state == "unchanged"
                && s.matched_environment.is_none()
                && s.base_snapshot_id.and_then(|id| bases.get(&id)).is_some_and(|b| same_content(s, b))
        };
        if !list.iter().all(fits) {
            continue;
        }
        let entries: Vec<Entry> = list.iter().map(|s| entry_of(s)).collect();
        let Some(g) = manifest::groups(&entries, grouping).into_iter().next() else { continue };
        let base_ids = list.iter().filter_map(|s| s.base_snapshot_id).collect();
        candidates.insert(key, Candidate { base_ids, hash: g.hash });
    }
    let sources = holders(db, &candidates).await?;
    if sources.is_empty() {
        return Ok(0);
    }
    let txn = db.begin().await?;
    record_sources(&txn, build.id, &candidates, &sources).await?;
    let keys: Vec<String> = sources.keys().cloned().collect();
    let deleted = txn
        .execute_raw(Statement::from_sql_and_values(
            DbBackend::Postgres,
            "DELETE FROM snapshots WHERE build_id = $1 AND group_key = ANY($2) AND platform <> 'visualci'",
            [build.id.into(), keys.into()],
        ))
        .await?
        .rows_affected();
    txn.commit().await?;
    Ok(deleted)
}
