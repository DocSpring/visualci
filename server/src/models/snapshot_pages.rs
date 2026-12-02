//! A snapshot's pages as compared with its baseline.
//!
//! Rows are stored only for a comparison that found something: an added snapshot, a change, a page within the
//! threshold or accepted as a variant, pages that moved. An unchanged snapshot (every page the same as its base, in
//! order) stores none, and neither do the snapshots a build reads from another build (`effective_snapshots`): their
//! pages are read from the snapshot itself ([`of_many`]). Page text is stored once in `texts`, by hash.

use std::collections::HashMap;

use loco_rs::prelude::*;

pub use super::_entities::snapshot_pages::{self, ActiveModel, Entity, Model};
use super::{
    _entities::{builds, projects, renders as render_rows},
    build_settings::BuildSettings,
    renders::{self, RenderPage},
    snapshots, texts,
};
use crate::blobstore::BlobStore;

impl ActiveModelBehavior for ActiveModel {}

/// One page of a snapshot's comparison, with its text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    pub position: i32,
    pub op: String,
    pub state: String,
    pub head_index: Option<i32>,
    pub base_index: Option<i32>,
    pub head_image: Option<String>,
    pub base_image: Option<String>,
    pub head_text: Option<String>,
    pub base_text: Option<String>,
    pub diff_id: Option<i64>,
}

/// A page row to store: [`Page`] for one snapshot.
pub struct NewPage {
    pub snapshot_id: i64,
    pub page: Page,
}

/// Store page rows, their texts first.
///
/// # Errors
/// On a database error.
pub async fn insert(db: &impl ConnectionTrait, rows: Vec<NewPage>) -> ModelResult<()> {
    if rows.is_empty() {
        return Ok(());
    }
    let bodies: Vec<&str> = rows
        .iter()
        .flat_map(|r| [r.page.head_text.as_deref(), r.page.base_text.as_deref()])
        .flatten()
        .collect();
    texts::store(db, &bodies).await?;
    let models: Vec<ActiveModel> = rows
        .into_iter()
        .map(|r| {
            let p = r.page;
            ActiveModel {
                snapshot_id: Set(r.snapshot_id),
                position: Set(p.position),
                op: Set(p.op),
                state: Set(p.state),
                head_index: Set(p.head_index),
                base_index: Set(p.base_index),
                head_image: Set(p.head_image),
                base_image: Set(p.base_image),
                head_text_sha: Set(p.head_text.as_deref().map(texts::sha)),
                base_text_sha: Set(p.base_text.as_deref().map(texts::sha)),
                diff_id: Set(p.diff_id),
                ..Default::default()
            }
        })
        .collect();
    for chunk in models.chunks(1000) {
        Entity::insert_many(chunk.to_vec()).exec_without_returning(db).await?;
    }
    Ok(())
}

/// Whether a comparison's pages say nothing beyond "the same as the base": every page unchanged, in order, with the
/// same image and text. Those aren't stored: [`of_many`] reads them from the snapshot.
#[must_use]
pub fn plain_unchanged(pages: &[Page]) -> bool {
    pages.iter().enumerate().all(|(i, p)| {
        let i = i32::try_from(i).ok();
        p.op == "unchanged"
            && p.state == "unchanged"
            && p.head_index == i
            && p.base_index == i
            && p.head_image == p.base_image
            && p.head_text == p.base_text
            && p.diff_id.is_none()
    })
}

impl From<(Model, &HashMap<String, String>)> for Page {
    fn from((m, texts): (Model, &HashMap<String, String>)) -> Self {
        let text = |sha: Option<String>| sha.map(|s| texts.get(&s).cloned().unwrap_or_default());
        Self {
            position: m.position,
            op: m.op,
            state: m.state,
            head_index: m.head_index,
            base_index: m.base_index,
            head_image: m.head_image,
            base_image: m.base_image,
            head_text: text(m.head_text_sha),
            base_text: text(m.base_text_sha),
            diff_id: m.diff_id,
        }
    }
}

/// Each snapshot's pages, by snapshot id, in order: its stored rows, or for an unchanged snapshot (one of its own
/// build's, or one read from another build) its pages as themselves. With `with_text`, every page's text (text
/// snapshots' normalized as they were compared, which needs the store); without it, only stored rows' text.
///
/// # Errors
/// On a database error, or when a text snapshot's file is missing.
pub async fn of_many(
    db: &impl ConnectionTrait,
    store: Option<&BlobStore>,
    list: &[&snapshots::Model],
    with_text: bool,
) -> Result<HashMap<i64, Vec<Page>>> {
    let own: Vec<i64> = list.iter().filter(|s| !s.sourced).map(|s| s.id).collect();
    let mut rows: Vec<Model> = Vec::new();
    for chunk in own.chunks(1000) {
        rows.extend(
            Entity::find()
                .filter(snapshot_pages::Column::SnapshotId.is_in(chunk.to_vec()))
                .order_by_asc(snapshot_pages::Column::SnapshotId)
                .order_by_asc(snapshot_pages::Column::Position)
                .all(db)
                .await?,
        );
    }
    let shas: Vec<String> =
        rows.iter().flat_map(|r| [r.head_text_sha.clone(), r.base_text_sha.clone()]).flatten().collect();
    let stored_texts = texts::load(db, &shas).await?;
    let mut out: HashMap<i64, Vec<Page>> = HashMap::new();
    for r in rows {
        out.entry(r.snapshot_id).or_default().push(Page::from((r, &stored_texts)));
    }

    // The rest are unchanged (or have no pages: pending, failed, removed).
    let plain: Vec<&snapshots::Model> =
        list.iter().copied().filter(|s| s.state == "unchanged" && !out.contains_key(&s.id)).collect();
    let render_ids: Vec<i64> = plain.iter().filter_map(|s| s.render_id).collect();
    let mut renders_by_id: HashMap<i64, Vec<RenderPage>> = HashMap::new();
    for chunk in render_ids.chunks(1000) {
        for r in render_rows::Entity::find().filter(render_rows::Column::Id.is_in(chunk.to_vec())).all(db).await? {
            renders_by_id.insert(r.id, r.pages());
        }
    }
    let render_texts = if with_text {
        let shas: Vec<String> = renders_by_id.values().flatten().map(|p| p.text_sha.clone()).collect();
        texts::load(db, &shas).await?
    } else {
        HashMap::new()
    };
    let mut settings_of: HashMap<i64, (builds::Model, projects::Model)> = HashMap::new();
    for s in plain {
        let pages: Vec<(Option<String>, Option<String>)> = match s.kind.as_str() {
            "document" => s
                .render_id
                .and_then(|id| renders_by_id.get(&id))
                .map(|pages| {
                    pages
                        .iter()
                        .map(|p| {
                            let image = (!p.image.is_empty()).then(|| p.image.clone());
                            let text = with_text.then(|| render_texts.get(&p.text_sha).cloned().unwrap_or_default());
                            (image, text)
                        })
                        .collect()
                })
                .unwrap_or_default(),
            "image" => vec![(s.source_blob.clone(), with_text.then(String::new))],
            _ => {
                let text = match store.filter(|_| with_text) {
                    Some(store) => Some(normalized_text(db, store, s, &mut settings_of).await?),
                    None => None,
                };
                vec![(None, text)]
            }
        };
        let synthesized = pages
            .into_iter()
            .enumerate()
            .map(|(i, (image, text))| {
                let i = i32::try_from(i).unwrap_or(i32::MAX);
                Page {
                    position: i,
                    op: "unchanged".into(),
                    state: "unchanged".into(),
                    head_index: Some(i),
                    base_index: Some(i),
                    head_image: image.clone(),
                    base_image: image,
                    head_text: text.clone(),
                    base_text: text,
                    diff_id: None,
                }
            })
            .collect();
        out.insert(s.id, synthesized);
    }
    Ok(out)
}

/// One snapshot's pages, with their text ([`of_many`]).
///
/// # Errors
/// On a database error, or when a text snapshot's file is missing.
pub async fn of(db: &impl ConnectionTrait, store: &BlobStore, snapshot: &snapshots::Model) -> Result<Vec<Page>> {
    Ok(of_many(db, Some(store), &[snapshot], true).await?.remove(&snapshot.id).unwrap_or_default())
}

/// A text snapshot's text as it was compared: normalized in its format with its build's ignore rules.
async fn normalized_text(
    db: &impl ConnectionTrait,
    store: &BlobStore,
    snapshot: &snapshots::Model,
    settings_of: &mut HashMap<i64, (builds::Model, projects::Model)>,
) -> Result<String> {
    let sha = snapshot.source_blob.clone().ok_or_else(|| Error::string("text without a blob"))?;
    let raw = String::from_utf8_lossy(&store.get(&sha).await?).into_owned();
    let Some(format) = snapshot.text_format() else { return Ok(raw) };
    if !settings_of.contains_key(&snapshot.build_id) {
        let build = builds::Entity::find_by_id(snapshot.build_id).one(db).await?.ok_or(Error::NotFound)?;
        let project = projects::Entity::find_by_id(build.project_id).one(db).await?.ok_or(Error::NotFound)?;
        settings_of.insert(snapshot.build_id, (build, project));
    }
    let (build, project) = &settings_of[&snapshot.build_id];
    let settings = BuildSettings::new(project, build);
    let rules = settings.compiled_rules(snapshot);
    Ok(visualci_core::snapshot_text::normalize(format, &raw, &rules).text)
}
