//! Recording snapshots in a build: [`register_all`], the rule on a name sent twice, and the renders a document reuses.

use std::collections::{HashMap, HashSet};

use laravel::db;

use super::{ALREADY_UPLOADED, SnapshotParams};
use crate::domain::ci_jobs::CiJob;
use crate::models::{Build, Snapshot};

/// What a client must do for a registered snapshot.
pub struct Registration {
    pub snapshot: Snapshot,
    /// Upload the file: its blob isn't stored yet and no render of it exists.
    pub needs_upload: bool,
}

/// A snapshot [`register_all`] recorded.
pub struct Registered {
    pub name: String,
    pub platform: String,
    /// Upload the file: its blob isn't stored yet and no render of it exists.
    pub needs_upload: bool,
}

/// The usable renders (done, queued or rendering) among these (source fingerprint, renderer) pairs of a project, in
/// one query, each noted as reused.
///
/// # Errors
/// On a database error.
pub async fn usable_renders(
    project_id: i64,
    wanted: &[(String, String)],
) -> laravel::Result<HashMap<(String, String), i64>> {
    let mut out = HashMap::new();
    for chunk in wanted.chunks(10_000) {
        let rows = db::query!(
            "SELECT r.id, r.source_fingerprint, r.renderer FROM renders r \
             JOIN (VALUES {...chunk(0, 1)}) AS w (fingerprint, renderer) \
               ON r.source_fingerprint = w.fingerprint AND r.renderer = w.renderer \
             WHERE r.project_id = {project_id} AND r.state <> 'failed'"
        )
        .select()
        .await?;
        for r in rows {
            out.insert((r.try_get("source_fingerprint")?, r.try_get("renderer")?), r.try_get::<i64>("id")?);
        }
    }
    // Reused: retention leaves their images and texts alone while this build is new.
    let ids: Vec<i64> = out.values().copied().collect();
    crate::domain::renders::mark_all_used(&ids).await?;
    Ok(out)
}

fn conflict(params: &SnapshotParams) -> String {
    let platform = if params.platform.is_empty() { String::new() } else { format!(" ({})", params.platform) };
    format!(
        "{}{platform} was {ALREADY_UPLOADED} with other content: snapshot names must be unique across a build's jobs \
         and shards",
        params.name
    )
}

/// One snapshot row as [`register_all`] writes it.
struct Row<'a> {
    pid: laravel::str::Uuid,
    build_id: i64,
    group_key: String,
    name: &'a str,
    platform: &'a str,
    kind: &'a str,
    format: Option<String>,
    fingerprint: String,
    sha256: Option<&'a str>,
    render_id: Option<i64>,
    engine: &'a Option<String>,
    threshold: Option<f64>,
    aa: Option<bool>,
    meta: serde_json::Value,
    ignore_rules: serde_json::Value,
    environment: String,
    state: &'static str,
    error: Option<&'a str>,
    unstable: Option<&'static str>,
    job: Option<&'a str>,
    attempt: Option<&'a str>,
}

/// Record a snapshot in a build: [`register_all`] for one, with its row.
///
/// # Errors
/// `Ok(Err(message))` for a conflict; `Err` on a database error.
pub async fn register(
    build: &Build,
    settings: &crate::domain::build_settings::BuildSettings<'_>,
    renderer_version: &str,
    params: &SnapshotParams,
) -> laravel::Result<Result<Registration, String>> {
    let registered = match register_all(build, settings, renderer_version, std::slice::from_ref(params), None).await? {
        Ok(r) => r,
        Err(message) => return Ok(Err(message)),
    };
    let needs_upload = registered.first().is_some_and(|r| r.needs_upload);
    let snapshot = Snapshot::query()
        .filter(
            Snapshot::build_id.eq(build.id)
                & Snapshot::name.eq(params.name.as_str())
                & Snapshot::platform.eq(params.platform.as_str()),
        )
        .first()
        .await?
        .ok_or_else(|| laravel::Error::msg("the registered snapshot wasn't saved"))?;
    Ok(Ok(Registration { snapshot, needs_upload }))
}

/// Record snapshots in a build (each replacing one with the same name and platform), and say for each, in the order
/// sent, whether its file must be uploaded. The same name twice with the same file is a retry and fine; other content
/// is a naming bug in the suite (two jobs or shards sending one name), refused with [`ALREADY_UPLOADED`] in the message,
/// unless `sent_by`, the CI job sending them, is another attempt of the job that sent the snapshot (sc-12987): a rerun
/// of a failed job replaces what its earlier attempt sent.
///
/// A snapshot sent without a fingerprint (sc-8999) takes the one its blob has: an image's pixel fingerprint, a PDF's
/// (from the renderer that drew it), a text's SHA-256. A blob the server hasn't fingerprinted yet leaves it empty, and
/// processing fills it in once the file has arrived ([`crate::domain::processing`]).
///
/// The same few statements whatever the number of snapshots: the blobs' upsert and read, one query for the documents'
/// renders (and one noting those reused), and the snapshots' upsert.
///
/// # Errors
/// `Ok(Err(message))` for a conflict; `Err` on a database error.
pub async fn register_all(
    build: &Build,
    settings: &crate::domain::build_settings::BuildSettings<'_>,
    renderer_version: &str,
    params: &[SnapshotParams],
    sent_by: Option<&CiJob>,
) -> laravel::Result<Result<Vec<Registered>, String>> {
    // A fork pull request's build takes a capped number (sc-12111), reserved before anything is written
    if let Err(refused) = crate::forge::fork_uploads::reserve_snapshots(build, params).await? {
        return Ok(Err(refused));
    }
    // A name sent twice in one request: once with the same file is a retry (the last one is written), with another
    // file a conflict.
    let mut last: HashMap<(&str, &str), usize> = HashMap::new();
    for (i, p) in params.iter().enumerate() {
        if let Some(&j) = last.get(&(p.name.as_str(), p.platform.as_str()))
            && params[j].sha256 != p.sha256
        {
            return Ok(Err(conflict(p)));
        }
        last.insert((p.name.as_str(), p.platform.as_str()), i);
    }

    let files: Vec<crate::domain::blobs::NewBlob> = params
        .iter()
        .filter(|p| p.error.is_none())
        .map(|p| crate::domain::blobs::NewBlob {
            sha256: p.sha256.clone(),
            size: p.size,
            content_type: p.content_type.clone(),
        })
        .collect();
    let blobs = crate::domain::blobs::register_many(&files).await?;
    let fingerprints: Vec<String> = params
        .iter()
        .map(|p| {
            p.fingerprint
                .clone()
                .or_else(|| {
                    p.error
                        .is_none()
                        .then(|| crate::domain::blobs::known_fingerprint(p.kind(), blobs.get(&p.sha256), &p.sha256))?
                })
                .unwrap_or_default()
        })
        .collect();
    let renderer_keys: Vec<String> =
        params.iter().map(|p| settings.renderer_key(&p.name, p.engine.as_deref(), renderer_version)).collect();
    let mut wanted: Vec<(String, String)> = params
        .iter()
        .zip(&fingerprints)
        .zip(&renderer_keys)
        .filter(|((p, fp), _)| p.kind() == "document" && p.error.is_none() && !fp.is_empty())
        .map(|((_, fp), key)| (fp.clone(), key.clone()))
        .collect();
    wanted.sort_unstable();
    wanted.dedup();
    let renders = usable_renders(build.project_id, &wanted).await?;
    let render_of = |i: usize| -> Option<i64> {
        (params[i].kind() == "document" && params[i].error.is_none() && !fingerprints[i].is_empty())
            .then(|| renders.get(&(fingerprints[i].clone(), renderer_keys[i].clone())).copied())
            .flatten()
    };

    let grouping = crate::domain::groups::grouping(build.group_depth);
    // Rows go in by (name, platform), never request order: two overlapping registrations for one build then take
    // their rows' locks in the same order, so they can't deadlock (sc-11754).
    let mut order: Vec<usize> = last.values().copied().collect();
    order
        .sort_unstable_by(|&a, &b| (&params[a].name, &params[a].platform).cmp(&(&params[b].name, &params[b].platform)));
    let rows: Vec<Row<'_>> = order
        .iter()
        .map(|&i| {
            let p = &params[i];
            Row {
                pid: laravel::str::uuid7(),
                build_id: build.id,
                group_key: grouping.key(&p.name),
                name: &p.name,
                platform: &p.platform,
                kind: p.kind(),
                format: p.text_format().map(|f| f.as_str().to_string()),
                fingerprint: fingerprints[i].clone(),
                sha256: p.error.is_none().then_some(p.sha256.as_str()),
                render_id: render_of(i),
                engine: &p.engine,
                threshold: p.threshold,
                aa: p.ignore_anti_aliasing,
                meta: if p.meta.is_null() { serde_json::json!({}) } else { p.meta.clone() },
                ignore_rules: serde_json::to_value(p.ignore.clone().unwrap_or_default()).unwrap_or_default(),
                environment: crate::domain::environments::for_kind(p.kind(), &build.environment),
                state: if p.error.is_some() { "failed" } else { "pending" },
                error: p.error.as_deref(),
                unstable: p.unstable.then_some(crate::domain::unstable::RUNS).or_else(|| {
                    p.meta.get("unsettled_after_captures").is_some().then_some(crate::domain::unstable::CAPTURE)
                }),
                job: sent_by.map(|j| j.job.as_str()),
                attempt: sent_by.map(|j| j.attempt.as_str()),
            }
        })
        .collect();
    // One statement a chunk, so two shards racing with different files can't both win: the update applies only over a
    // row carried forward, holding the same file (a retried request), or sent by an earlier attempt of the same CI job,
    // and a row not returned means another file already has the name.
    let mut saved: HashSet<(String, String)> = HashSet::with_capacity(rows.len());
    for chunk in rows.chunks(2_000) {
        let returned = db::query!(
            "INSERT INTO snapshots (pid, build_id, group_key, name, platform, kind, format, source_fingerprint, \
               source_blob, render_id, engine, threshold, ignore_anti_aliasing, meta, ignore_rules, environment, state, \
               error, unstable, sent_by_job, sent_by_attempt) \
             VALUES {...chunk(pid, build_id, group_key, name, platform, kind, format, fingerprint, sha256, render_id, \
               engine, threshold, aa, meta, ignore_rules, environment, state, error, unstable, job, attempt)} \
             ON CONFLICT (build_id, name, platform) DO UPDATE SET kind = EXCLUDED.kind, format = EXCLUDED.format, \
               source_fingerprint = EXCLUDED.source_fingerprint, source_blob = EXCLUDED.source_blob, \
               render_id = EXCLUDED.render_id, engine = EXCLUDED.engine, threshold = EXCLUDED.threshold, \
               ignore_anti_aliasing = EXCLUDED.ignore_anti_aliasing, meta = EXCLUDED.meta, \
               ignore_rules = EXCLUDED.ignore_rules, environment = EXCLUDED.environment, state = EXCLUDED.state, \
               matched_environment = NULL, baseline_id = NULL, group_key = EXCLUDED.group_key, carried_forward = false, \
               base_snapshot_id = NULL, review = NULL, error = EXCLUDED.error, unstable = EXCLUDED.unstable, \
               sent_by_job = EXCLUDED.sent_by_job, sent_by_attempt = EXCLUDED.sent_by_attempt, updated_at = now() \
             WHERE snapshots.carried_forward OR snapshots.source_blob IS NOT DISTINCT FROM EXCLUDED.source_blob \
               OR (snapshots.sent_by_job = EXCLUDED.sent_by_job \
                 AND snapshots.sent_by_attempt IS DISTINCT FROM EXCLUDED.sent_by_attempt) \
             RETURNING name, platform"
        )
        .select()
        .await?;
        for r in returned {
            saved.insert((r.try_get("name")?, r.try_get("platform")?));
        }
    }
    if let Some(&i) = order.iter().find(|&&i| !saved.contains(&(params[i].name.clone(), params[i].platform.clone()))) {
        return Ok(Err(conflict(&params[i])));
    }
    Ok(Ok(params
        .iter()
        .map(|p| {
            let i = last[&(p.name.as_str(), p.platform.as_str())];
            let uploaded = blobs.get(&params[i].sha256).is_some_and(crate::domain::blobs::is_uploaded);
            Registered {
                name: p.name.clone(),
                platform: p.platform.clone(),
                needs_upload: params[i].error.is_none() && render_of(i).is_none() && !uploaded,
            }
        })
        .collect()))
}
