//! The warnings that say which earlier build a build follows (`reruns::follow`), and reading them back: the build page
//! shows a follower's notice from them.

/// The warning on a build that was sent no snapshots and follows an earlier one.
#[must_use]
pub fn covered_warning(number: i32) -> String {
    format!(
        "No snapshots were sent in this run; build #{number} already covers this commit (a rerun of failed jobs?), so \
         this build shows its result."
    )
}

/// The warning on a build that was finished empty on purpose and follows the branch's earlier build of its suite,
/// whose changes aren't approved.
#[must_use]
pub fn behind_warning(number: i32) -> String {
    format!(
        "No snapshots were sent in this run on purpose (its inputs unchanged?), but build #{number} (this branch's \
         last build of the suite, or the build whose review superseded it) isn't approved (waiting for review, \
         rejected or failed), so this build shows its result rather than passing on the old baseline. Review build \
         #{number}, or send this suite's snapshots again."
    )
}

/// The warning on a build that was sent the same snapshots as an earlier one and follows it.
#[must_use]
pub fn twin_warning(number: i32) -> String {
    format!(
        "This run sent the same snapshots of this commit as build #{number} (a workflow that runs on both push and \
         pull_request?), so this build shows its result instead of comparing them again."
    )
}

/// Why a build follows build #`number`, from its warning: `twin` ([`twin_warning`]), `covered` ([`covered_warning`]) or
/// `behind` ([`behind_warning`]).
#[must_use]
pub fn follow_kind(warning: &str, number: i32) -> Option<&'static str> {
    [("twin", twin_warning(number)), ("covered", covered_warning(number)), ("behind", behind_warning(number))]
        .into_iter()
        .find_map(|(kind, w)| (w == warning).then_some(kind))
}

/// The build a warning says this build follows: the number in a [`twin_warning`], [`covered_warning`] or
/// [`behind_warning`].
#[must_use]
pub fn followed_in(warning: &str) -> Option<i32> {
    warning.match_indices('#').find_map(|(at, _)| {
        let digits: String = warning[at + 1..].chars().take_while(char::is_ascii_digit).collect();
        let n = digits.parse().ok()?;
        [twin_warning(n), covered_warning(n), behind_warning(n)].iter().any(|w| w == warning).then_some(n)
    })
}
