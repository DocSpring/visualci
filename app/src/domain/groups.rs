//! Build groups (sc-8868, docs/design-storage.md): a large suite's snapshot names in groups, each checked by hash
//! against its baseline, and read from the build that holds it when unchanged.

use visualci_core::manifest::Grouping;

/// The grouping a build used: the client's `group_depth`, else all but the last two path segments.
#[must_use]
pub fn grouping(depth: Option<i32>) -> Grouping {
    match depth {
        Some(n) if n > 0 => Grouping::Depth(usize::try_from(n).unwrap_or(1)),
        _ => Grouping::AllButLastTwo,
    }
}

use std::collections::{BTreeMap, HashMap, HashSet};

use laravel::db;
use visualci_core::manifest::{self, Entry};

use super::snapshots::{CONFIG_PLATFORM, is_config_item};
use crate::models::{Build, Project, Snapshot};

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
    /// Absent for the default grouping (all but the last two segments), else the leading segments kept.
    #[serde(default)]
    pub group_depth: Option<i32>,
    #[serde(default)]
    pub groups: Vec<GroupParam>,
    /// The shard sending these groups, for a sharded build: groups must not span shards.
    #[serde(default)]
    pub shard: Option<i32>,
    /// What an image's entry hashes (sc-8999): `fingerprint` (the default: its pixel fingerprint, which published CLIs
    /// decode every image for), or `sha256` (its file's hash, so the client decodes nothing). Documents and texts hash
    /// their fingerprints either way.
    #[serde(default)]
    pub image_hash: Option<String>,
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

/// A stored snapshot as a manifest entry: the same fields, normalized the same way, as the CLI hashes.
#[must_use]
pub fn entry_of(s: &Snapshot) -> Entry {
    entry_with(s, false)
}

/// [`entry_of`], with an image's entry naming its file's SHA-256 instead of its pixel fingerprint when
/// `images_by_sha256` (a client that sent `image_hash: sha256`).
#[must_use]
pub fn entry_with(s: &Snapshot, images_by_sha256: bool) -> Entry {
    let fingerprint = if images_by_sha256 && s.kind == "image" {
        s.source_blob.clone().unwrap_or_default()
    } else {
        s.source_fingerprint.clone()
    };
    Entry {
        name: s.name.clone(),
        platform: s.platform.clone(),
        kind: s.kind.clone(),
        fingerprint,
        format: s.format.clone(),
        engine: s.engine.clone(),
        threshold: s.threshold,
        ignore_anti_aliasing: s.ignore_anti_aliasing,
        ignore: s.ignore_rules.clone(),
    }
}

/// Compare a build's manifest and groups with its baseline's, record them, and say which groups the client must send.
/// A group is recorded once per build: a second shard naming a group another already sent is refused.
///
/// # Errors
/// `Ok(Err(message))` for a build that isn't receiving any more, a bad group, or a group another shard sent; `Err` on
/// a database error.
pub async fn check(build: &Build, project: &Project, params: &CheckParams) -> laravel::Result<Result<Checked, String>> {
    if build.state != "receiving" {
        return Ok(Err("the build isn't receiving snapshots any more".into()));
    }
    if params.groups.len() > 100_000 {
        return Ok(Err("at most 100000 groups".into()));
    }
    if build.group_depth.is_some() && build.group_depth != params.group_depth {
        return Ok(Err("every shard must group names the same way (group_depth)".into()));
    }
    let images_by_sha256 = match params.image_hash.as_deref() {
        None | Some("fingerprint") => false,
        Some("sha256") => true,
        Some(other) => return Ok(Err(format!("image_hash must be fingerprint or sha256, not {other:?}"))),
    };
    let grouping = grouping(params.group_depth);
    // The baseline's side, from the server's own rows: each snapshot's approved version.
    let (resolved, anchor) = super::baselines::resolve(build, project).await?;
    let entries: Vec<Entry> = resolved
        .values()
        .map(|r| &r.snapshot)
        .filter(|s| s.platform != CONFIG_PLATFORM)
        .map(|s| entry_with(s, images_by_sha256))
        .collect();
    let baseline_groups: HashMap<String, String> =
        manifest::groups(&entries, grouping).into_iter().map(|g| (g.key, g.hash)).collect();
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
            rows.insert(g.key, (g.hash, i32::try_from(g.count).unwrap_or(i32::MAX), true));
        }
    } else {
        let mut seen = HashSet::new();
        for g in &params.groups {
            if !seen.insert(g.key.clone()) {
                return Ok(Err(format!("group {:?} is listed twice", g.key)));
            }
            if g.key.len() > 1000 || g.hash.len() > 200 || g.count < 0 {
                return Ok(Err(format!("group {:?} isn't valid", g.key)));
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

    let (id, shard, depth) = (build.id, params.shard, params.group_depth);
    let same_as = anchor.as_ref().filter(|_| manifest_matched).map(|a| a.id);
    let recorded: Result<(), String> = db::transaction(async |_| {
        for (key, (hash, count, matched)) in &rows {
            let inserted = db::query!(
                "INSERT INTO build_groups (build_id, key, hash, snapshot_count, matched, shard) \
                 VALUES ({id}, {key}, {hash}, {count}, {matched}, {shard}) ON CONFLICT (build_id, key) DO NOTHING"
            )
            .insert()
            .await?
            .rows_affected();
            if inserted == 0 {
                return Err(laravel::Error::msg(format!(
                    "group {key:?} was already sent for this build (by another shard?): groups can't span shards; group \
                     by a deeper prefix (group_depth) or keep each group's snapshots in one shard"
                )));
            }
        }
        // A build that listed its groups has said what it holds: one whose groups all matched sends no files, and
        // isn't an empty build.
        db::query!(
            "UPDATE builds SET group_depth = {depth}, allow_empty = true, \
               manifest_same_as_build_id = COALESCE({same_as}, manifest_same_as_build_id), updated_at = now() \
             WHERE id = {id}"
        )
        .update()
        .await?;
        Ok(())
    })
    .await
    .map_err(|e| e.to_string());
    Ok(recorded.map(|()| out))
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
pub async fn carry(build: &Build) -> laravel::Result<Carry> {
    if build.manifest_same_as_build_id.is_some() {
        return Ok(Carry::All);
    }
    let id = build.id;
    let keys: Vec<String> = db::query!("SELECT key FROM build_groups WHERE build_id = {id} AND matched")
        .select()
        .await?
        .iter()
        .filter_map(|r| r.try_get("key").ok())
        .collect();
    if keys.is_empty() {
        return Ok(Carry::Nothing);
    }
    Ok(Carry::Groups(grouping(build.group_depth), keys.into_iter().collect()))
}

/// Group checks to charge: one for a whole-manifest match, else one per matched group.
///
/// # Errors
/// On a database error.
pub async fn checks(build: &Build) -> laravel::Result<i64> {
    if build.manifest_same_as_build_id.is_some() {
        return Ok(1);
    }
    let id = build.id;
    Ok(db::query!("SELECT COUNT(*) FROM build_groups WHERE build_id = {id} AND matched").scalar().await?.unwrap_or(0))
}

/// A build's groups for the UI and `get_build`: how many matched (with their snapshot count) and the build they're
/// the same as, and the changed ones. `None` for a build that sent no groups.
///
/// # Errors
/// On a database error.
pub async fn summary(build: &Build) -> laravel::Result<Option<serde_json::Value>> {
    let id = build.id;
    let rows = db::query!(
        "SELECT key, snapshot_count, matched FROM build_groups WHERE build_id = {id} AND matched IS NOT NULL ORDER BY key"
    )
    .select()
    .await?;
    if rows.is_empty() {
        return Ok(None);
    }
    let (mut unchanged, mut snapshots_unchanged, mut changed) = (Vec::new(), 0i64, Vec::new());
    for r in &rows {
        let key: String = r.try_get("key")?;
        let count: i32 = r.try_get("snapshot_count")?;
        if r.try_get::<bool>("matched")? {
            snapshots_unchanged += i64::from(count);
            unchanged.push(key);
        } else {
            changed.push(key);
        }
    }
    let same_as = match build.manifest_same_as_build_id.or(build.base_build_id) {
        Some(id) => Build::find(id).await?.map(|b| b.number),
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
pub fn same_content(a: &Snapshot, b: &Snapshot) -> bool {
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

struct Wanted {
    key: String,
    base_id: i64,
}

/// Of these groups, the ones one earlier build of the same project holds exactly (the same group key, every baseline
/// its own row, and no other row of the group there), with that build. Never another project's build: retention and the
/// demo reset rely on a group reading only from its own project.
///
/// # Errors
/// On a database error.
pub async fn holders(
    project_id: i64,
    candidates: &BTreeMap<String, Candidate>,
) -> laravel::Result<BTreeMap<String, i64>> {
    let wanted: Vec<Wanted> = candidates
        .iter()
        .flat_map(|(key, c)| c.base_ids.iter().map(|id| Wanted { key: key.clone(), base_id: *id }))
        .collect();
    let mut out = BTreeMap::new();
    if wanted.is_empty() {
        return Ok(out);
    }
    // A group's rows all go in one query, so its whole membership is checked together.
    let mut chunk: Vec<Wanted> = Vec::new();
    let mut groups = wanted.into_iter().peekable();
    while let Some(w) = groups.next() {
        let last_of_group = groups.peek().is_none_or(|n| n.key != w.key);
        chunk.push(w);
        if last_of_group && (chunk.len() >= 20_000 || groups.peek().is_none()) {
            let rows = db::query!(
                "WITH wanted (key, base_id) AS (VALUES {...chunk(key, base_id)}), \
                 found AS ( \
                   SELECT w.key, MIN(b.build_id) AS holder, COUNT(*) AS n FROM wanted w \
                   LEFT JOIN snapshots b ON b.id = w.base_id \
                   GROUP BY w.key \
                   HAVING bool_and(b.id IS NOT NULL AND b.group_key = w.key AND b.platform <> 'visualci') \
                     AND COUNT(DISTINCT b.build_id) = 1) \
                 SELECT f.key, f.holder FROM found f JOIN builds hb ON hb.id = f.holder AND hb.project_id = {project_id} \
                 WHERE (SELECT COUNT(*) FROM snapshots h WHERE h.build_id = f.holder AND h.group_key = f.key \
                          AND h.platform <> 'visualci') = f.n \
                   AND NOT EXISTS (SELECT 1 FROM snapshots h WHERE h.build_id = f.holder AND h.group_key = f.key \
                          AND h.state IN ('pending', 'failed', 'removed'))"
            )
            .select()
            .await?;
            for r in rows {
                out.insert(r.try_get::<String>("key")?, r.try_get::<i64>("holder")?);
            }
            chunk.clear();
        }
    }
    Ok(out)
}

/// Record groups as read from their holders. A group the client checked keeps its check. `skipped` names the groups a
/// subset build read only because it ran none of their jobs (`build_groups.skipped`): they say nothing of the run.
///
/// # Errors
/// On a database error.
pub async fn record_sources(
    build_id: i64,
    candidates: &BTreeMap<String, Candidate>,
    sources: &BTreeMap<String, i64>,
    skipped: &HashSet<String>,
) -> laravel::Result<()> {
    for (key, holder) in sources {
        let Some(c) = candidates.get(key) else { continue };
        let (hash, count) = (c.hash.as_str(), i32::try_from(c.base_ids.len()).unwrap_or(i32::MAX));
        let skipped = skipped.contains(key);
        db::query!(
            "INSERT INTO build_groups (build_id, key, hash, snapshot_count, source_build_id, skipped) \
             VALUES ({build_id}, {key}, {hash}, {count}, {holder}, {skipped}) \
             ON CONFLICT (build_id, key) DO UPDATE SET source_build_id = EXCLUDED.source_build_id, \
               skipped = EXCLUDED.skipped"
        )
        .insert()
        .await?;
    }
    Ok(())
}

/// After comparison: read every group of a CI build whose snapshots are all unchanged, and the same as their
/// baselines, from the build that holds those baselines, and delete the build's own rows of it. Runs while the build is
/// still processing, so no other build has anchored on it yet. Returns how many rows that saved.
///
/// # Errors
/// On a database error.
pub async fn source_unchanged(build: &Build) -> laravel::Result<u64> {
    if build.mode != "ci" {
        return Ok(0);
    }
    let own = Snapshot::query().filter(Snapshot::build_id.eq(build.id)).get().await?;
    let base_ids: Vec<i64> = own.iter().filter_map(|s| s.base_snapshot_id).collect();
    let mut bases: HashMap<i64, Snapshot> = HashMap::new();
    for chunk in base_ids.chunks(10_000) {
        for b in Snapshot::query().filter(Snapshot::id.is_in(chunk.to_vec())).get().await? {
            bases.insert(b.id, b);
        }
    }
    let mut by_key: BTreeMap<String, Vec<&Snapshot>> = BTreeMap::new();
    for s in &own {
        by_key.entry(s.group_key.clone()).or_default().push(s);
    }
    let grouping = grouping(build.group_depth);
    // A subset build's row carried only because CI skipped its job says nothing of the run: a group holding one keeps
    // its rows, so what the run sent stays apart from what it skipped (`baselines::merged_snapshots` reads a pull
    // request's builds that way). Recording such a group as read from an earlier build would make the skipped rows
    // look compared and unchanged, hiding an earlier build's change to them.
    let carry = if build.subset { Some(carry(build).await?) } else { None };
    let mut candidates = BTreeMap::new();
    for (key, list) in by_key {
        let fits = |s: &&Snapshot| {
            !carry.as_ref().is_some_and(|c| s.carried_forward && !c.covers(&s.name))
                && !is_config_item(s)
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
    let sources = holders(build.project_id, &candidates).await?;
    if sources.is_empty() {
        return Ok(0);
    }
    let (id, keys): (i64, Vec<String>) = (build.id, sources.keys().cloned().collect());
    db::transaction(async |_| {
        record_sources(id, &candidates, &sources, &HashSet::new()).await?;
        let mut deleted = 0;
        for chunk in keys.chunks(10_000) {
            let chunk = chunk.to_vec();
            deleted += db::query!(
                "DELETE FROM snapshots WHERE build_id = {id} AND group_key IN ({...chunk}) AND platform <> 'visualci'"
            )
            .delete()
            .await?;
        }
        Ok(deleted)
    })
    .await
}
