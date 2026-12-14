//! `get_build`'s `legend`: what each flag in this answer means, for only the flags it has. The tool's description stays
//! short, since every client reads it on connect, and an agent reads a flag's meaning when a build has that flag.

use serde_json::{Value, json};

/// Flags set on a listed snapshot, and what each one means.
const SNAPSHOT_FLAGS: &[(&str, &str)] = &[
    (
        "approved_elsewhere",
        "The same new version was already approved in another build, on another branch or earlier on this one. A \
         hint: it approves nothing. On its own branch, a CI build carries an earlier approval of the same added \
         content, or of the same change over the same base, by itself.",
    ),
    (
        "flaky",
        "This change's content differed on another run of the same commit, or flipped back and forth over the recent \
         builds of its branch or the default branch. Often something that differs between runs (the time, an \
         animation, a late font) rather than a real change: check it before approving, and make the test \
         deterministic. To find out, re-run the CI job on the same commit: VisualCI marks each snapshot that comes \
         out differently `unstable`.",
    ),
    (
        "unstable",
        "Its content differed between captures at the same commit: `runs` when the CLI's own runs differed, `rerun` \
         when another build of the commit had other content. The change may not be the code's: re-capture before \
         approving. `unstable_cause` is a guess from the two captures' pixels, and `unstable_fix` says what to change \
         in the test.",
    ),
    (
        "flip_of_build",
        "This page switches between two versions: reviewers approved each in turn, again and again, and this change \
         goes back to the version build N approved. Approving it only moves the baseline to the version the next \
         build may not have. Accept both with `review_page` and `action: \"variant\"` on its pages, or make the test \
         deterministic. Shown in place of `flaky` and `same_as_build`.",
    ),
    (
        "same_as_build",
        "A change back to the content build N had: a revert, or a flip whose baseline moved in between, which the \
         history can't tell apart. Check whether the change meant to undo something.",
    ),
    (
        "on_main_unreviewed",
        "The default branch has this change too, unreviewed (its newest build, still waiting for review). It's main's \
         change, not this pull request's: review it on main's build. `inherited` counts them.",
    ),
    (
        "already_on_main",
        "A pull request build's change that its base branch already has: the base branch's newest approved build \
         (`build`) holds the same version (or the same removal). The branch was compared with the base branch as it was \
         when it left it; rebasing drops these, leaving the pull request's own changes.",
    ),
    (
        "matches",
        "Every changed region is a change a merged pull request approved (two PRs that changed the same screen and \
         merged separately). Approve these with `review` and `only: \"matching\"`.",
    ),
    (
        "not_carried",
        "A merge queue build's change that a queued pull request approved, but not as this diff, so the approval \
         didn't carry: `base` when the base branch changed the snapshot after that build (the pull request's change \
         over a version nobody reviewed it on), `queue` when a pull request ahead in the queue did, `steps` when that \
         build approved it over the pull request's own earlier version, `version` when it approved other content, \
         `rejected` when that build rejected it. A removal's reasons are a change's. Look at what differs.",
    ),
    (
        "composed",
        "A merge queue build's change settled without a review: every changed region is one its pull requests (`prs`) \
         approved, with the same pixels before and after, and no two of them overlap.",
    ),
    (
        "derived",
        "A picture of other snapshots (visualci.yml `derived`, such as a landing page showing the app's screens). \
         `settled`: approved without a review: its sources were approved, and it changed only where it draws a \
         source that changed (`meta.derived_rects`). `waiting`: it settles once its sources are approved. `outside`: \
         it changed elsewhere, or where it draws a source that didn't change. `moved`: its rectangles aren't its \
         approved version's. `outside` and `moved` need a review like any change.",
    ),
    (
        "change_group",
        "The id of the change group this snapshot is in: other snapshots of the build changed in exactly the same way \
         (the same changed areas, with the same pixels before and after, wherever they are on the page). \
         `change_groups` lists each group once. Review them all with `review` and `group`.",
    ),
];

/// Fields of the build itself, and what each one means.
const BUILD_FIELDS: &[(&str, &str)] = &[
    ("config", "The visualci.yml the build was sent. Null when it had none: the project's settings applied."),
    (
        "change_groups",
        "Changed snapshots that changed in exactly the same way (a shared header or a font), each group once: its \
         `id`, how many snapshots it has (`count`), how many wait for review (`unreviewed`) and the first names. \
         Look at one member with get_snapshot, then approve or reject them all with `review` and `group`. A snapshot \
         with a change of its own beside the shared one isn't in the group.",
    ),
    (
        "suite_groups",
        "The CI client sent its suite in groups. `same_files_as_base`: groups whose files matched their approved \
         baselines', not uploaded, so unchanged. `files_changed`: groups uploaded and compared, which may still \
         compare unchanged. A group's key is by default its snapshots' names without their last two segments: \
         `a/b/c/story` is in group `a/b`. The snapshots' own states decide what to review.",
    ),
    (
        "settled_late",
        "How many screenshots changed between the client's first captures and then settled: two in a row matched, and \
         that one was sent. A page still loading (an image arriving), not a change. Each one's meta has \
         `settled_after_captures`. Many of them slow the run: wait for what loads before the screenshot.",
    ),
    (
        "timed_out",
        "Closed because nothing arrived for the project's `receive_timeout_minutes`. Its CI job most likely stopped \
         before finalizing: re-run the job.",
    ),
];

/// What a listed snapshot's missing fields mean, when the list leaves out the empty ones (sc-8891).
const LEAN: &str = "Each listed snapshot leaves out fields that are null, false, 0 or empty: no `review` means it \
                    hasn't been reviewed, and no `approved_elsewhere` means none.";

/// Adds `legend` to a `get_build` answer: each flag or field it has, with its meaning, for the listed `snapshots`.
/// `lean`: the list leaves out empty fields, which the legend says. Nothing when there's nothing to explain.
pub(super) fn add(answer: &mut Value, snapshots: &[Value], lean: bool) {
    let mut legend = serde_json::Map::new();
    if lean && !snapshots.is_empty() {
        legend.insert("snapshots".to_string(), json!(LEAN));
    }
    for (flag, meaning) in SNAPSHOT_FLAGS {
        if snapshots.iter().any(|s| !s[*flag].is_null()) {
            legend.insert((*flag).to_string(), json!(meaning));
        }
    }
    for (field, meaning) in BUILD_FIELDS {
        if !answer[*field].is_null() {
            legend.insert((*field).to_string(), json!(meaning));
        }
    }
    if !legend.is_empty() {
        answer["legend"] = Value::Object(legend);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explains_only_the_flags_the_answer_has() {
        let mut answer = json!({
            "config": null,
            "timed_out": true,
        });
        let snapshots = [json!({ "name": "a", "flaky": true, "approved_elsewhere": null }), json!({ "name": "b" })];
        add(&mut answer, &snapshots, false);
        let keys: Vec<&String> = answer["legend"].as_object().unwrap().keys().collect();
        assert_eq!(keys, ["flaky", "timed_out"]);
        // A lean list says what its missing fields mean
        add(&mut answer, &snapshots, true);
        assert!(answer["legend"]["snapshots"].as_str().unwrap().contains("hasn't been reviewed"));
    }

    #[test]
    fn an_answer_with_no_flags_has_no_legend() {
        let mut answer = json!({ "config": null });
        add(&mut answer, &[json!({ "name": "a", "approved_elsewhere": null })], false);
        assert!(answer.get("legend").is_none());
    }
}
