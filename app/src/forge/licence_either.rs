//! A licence file in the shape of Ruby's own: the project's terms, offered as a choice beside the GPL (Prawn's LICENSE:
//! "You can redistribute Prawn and/or modify it under either the terms of the GPLv2 or GPLv3 (see GPLv2 and GPLv3
//! files), or the conditions below:", then Matz's conditions for Ruby, changed a little). GitHub says NOASSERTION for
//! such a file, and it isn't any licence word for word: the conditions below are the project's own.
//!
//! It counts as the first GPL it offers whose terms a file in the repository's root has word for word
//! ([`super::gnu_notice::same_terms`]), when the offer opens the file in this one sentence ([`grant`]) and names only
//! GPL versions. One OSI choice is enough (a decision, 6 Dec 2026, [`super::licence_choice`]). The conditions below
//! aren't read: they're the other choice, so they can't narrow the GPL's, and the GPL forbids further restrictions
//! (GPL-2.0 section 6, GPL-3.0 section 7), as for [`super::gnu_notice`].
//!
//! Ruby's newer wording offers the "2-clause BSDL (see the file BSDL)" instead: not read, as a file named BSDL isn't
//! fetched as a licence's text.

use std::sync::LazyLock;

use super::open_source::{LicenceFile, TERMS};

/// Markers of struck-out or hidden text: [`super::open_source::detect`]'s.
const HIDDEN: [&str; 5] = ["~", "<del", "<s>", "<strike", "<!--"];

/// The most words the file may open with before the offer: a title and a copyright line ([`opening`]).
const OPENING: usize = 24;

/// Words the opening may not have, beyond [`TERMS`]: a reservation or an exception before the offer narrows it.
const RESERVING: [&str; 7] = ["rights", "reserved", "but", "however", "proprietary", "vendor", "excepted"];

/// Whether the words before the offer only open the file: a title and a copyright line, such as Ruby's own "Ruby is
/// copyrighted free software by Yukihiro Matsumoto" (Prawn's adds "produced by Gregory Brown along with community
/// contributions. See git log for authorship information. Licensing terms follow:"). At most [`OPENING`] words once
/// those last two sentences are set aside, none of them [`TERMS`] or [`RESERVING`]: "All rights reserved except
/// vendor/foo." before the offer isn't an opening.
fn opening(before: &str) -> bool {
    let before = before.replace("see git log for authorship information", " ").replace("licensing terms follow", " ");
    let words: Vec<&str> = before.split_whitespace().collect();
    words.len() <= OPENING && !words.iter().any(|w| TERMS.contains(w) || RESERVING.contains(w))
}

/// The GNU licences (their texts' names for [`super::gnu_notice::same_terms`]) the offer names, in its order: "you can
/// redistribute <it, or the repository's name `repo`> and/or modify it under either the terms of the <options> [(see
/// <files>)], or the conditions below", the options "GPLv2", "GPL v3", "GPL version 2" or "GPL" (any version) joined by
/// "or". `None` when the offer doesn't open the file ([`opening`]), or it names anything but a GPL.
#[must_use]
pub fn grant(text: &str, repo: Option<&str>) -> Option<Vec<&'static str>> {
    static OFFER: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
            r"you can redistribute (?P<subject>(?:\w+ ){1,3}?)and or modify it under either the terms of the (?P<options>(?:\w+ ){1,8}?)(?:see (?:\w+ ){1,8}?)?or the conditions below",
        )
        .expect("a valid pattern")
    });
    let lower = text.to_lowercase();
    if HIDDEN.iter().any(|m| lower.contains(m)) {
        return None;
    }
    let words: Vec<&str> = lower.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).take(120).collect();
    let joined = words.join(" ");
    let found = OFFER.captures(&joined)?;
    if !opening(&joined[..found.get(0)?.start()]) {
        return None;
    }
    // The project itself: "it", or the repository's name (`pdf-core`'s "PDF::Core").
    let subject = found["subject"].trim();
    let named = repo.is_some_and(|r| super::open_source::words(r).join(" ") == subject);
    if subject != "it" && !named {
        return None;
    }
    let mut texts = Vec::new();
    for option in found["options"].trim().split(" or ") {
        match option {
            "gplv2" | "gpl v2" | "gpl version 2" | "gpl 2" => texts.push("GPL-2.0"),
            "gplv3" | "gpl v3" | "gpl version 3" | "gpl 3" => texts.push("GPL-3.0"),
            "gpl" => texts.extend(["GPL-2.0", "GPL-3.0"]),
            _ => return None,
        }
    }
    Some(texts)
}

/// Read repository `repo`'s licence file as its offer ([`grant`]): the first GPL it offers whose terms are in it or
/// `beside` it, and the note's "read from".
#[must_use]
pub fn read(file: &LicenceFile, beside: &[LicenceFile], repo: Option<&str>) -> Option<(&'static str, String)> {
    grant(&file.text, repo)?.into_iter().find_map(|text_of| {
        let with = std::iter::once(file).chain(beside).find(|f| super::gnu_notice::same_terms(&f.text, text_of))?;
        let id = spdx::license_id(&format!("{text_of}-only"))?.name;
        Some((id, format!("the choice of the GPL in {}, with {id}'s text in {}", file.path, with.path)))
    })
}

#[cfg(test)]
#[path = "licence_either_tests.rs"]
mod tests;
