//! A licence file that is a GNU licence's notice rather than its text (openhtmltopdf's LICENSE: "you can redistribute
//! it and/or modify it under the terms of the GNU Lesser General Public License as published by the Free Software
//! Foundation, either version 2.1 of the License, or (at your option) any later version", with the licence's text in
//! LICENSE-LGPL-2.1.txt beside it). GitHub says NOASSERTION for such a file, and it isn't any licence word for word.
//!
//! It counts as that GNU licence when the notice's grant is the FSF's own wording ([`grant`]) and the repository's
//! root has the licence's text word for word ([`resolve`]). Other sentences in the notice aren't read: the GNU
//! licences forbid further restrictions (GPL-2.0 section 6, LGPL-2.1 section 10, GPL-3.0 and AGPL-3.0 section 7 let a
//! recipient remove them), so a restriction written beside the grant can't take it back.

use std::sync::LazyLock;

use super::open_source::{LicenceFile, detect};

/// The GNU licence a notice grants: its SPDX id (`LGPL-2.1-or-later`), and the licence whose text goes with it
/// (`LGPL-2.1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grant {
    pub id: String,
    pub text_of: &'static str,
}

/// The grant in a notice's text, in the FSF's wording (any case, punctuation and line breaks): "under the terms of
/// the GNU [Lesser|Affero] General Public License [as published by the Free Software Foundation], [either] version N
/// of the License[, or (at your option) any later version]". `None` when there's none, or two that differ.
#[must_use]
pub fn grant(text: &str) -> Option<Grant> {
    static GRANT: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
            r"under the terms of the gnu (?P<family>lesser |affero )?general public license (?:as published by the free software foundation )?(?:either )?version (?P<version>\d(?: \d)?) of the license(?P<later> or at your option any later version)?",
        )
        .expect("a valid pattern")
    });
    let words = text
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let mut found: Option<Grant> = None;
    for c in GRANT.captures_iter(&words) {
        let text_of = match (c.name("family").map(|m| m.as_str().trim()), &c["version"]) {
            (None, "2" | "2 0") => "GPL-2.0",
            (None, "3" | "3 0") => "GPL-3.0",
            (Some("lesser"), "2 1") => "LGPL-2.1",
            (Some("lesser"), "3" | "3 0") => "LGPL-3.0",
            (Some("affero"), "3" | "3 0") => "AGPL-3.0",
            _ => return None,
        };
        let later = if c.name("later").is_some() { "or-later" } else { "only" };
        let this = Grant { id: format!("{text_of}-{later}"), text_of };
        match &found {
            Some(f) if *f != this => return None,
            _ => found = Some(this),
        }
    }
    found
}

/// The licence a notice file grants, and the file beside it that is that licence's text word for word: `None` when
/// the notice has no grant ([`grant`]) or none of `beside` is its text. Blocking (it reads each file beside it).
#[must_use]
pub fn resolve(notice: &str, beside: &[LicenceFile]) -> Option<(Grant, String)> {
    let grant = grant(notice)?;
    let text = beside.iter().find(|f| {
        detect(&f.text).is_some_and(|d| {
            d.exact && d.id.strip_prefix(grant.text_of).is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))
        })
    })?;
    Some((grant, text.path.clone()))
}

/// Whether a file in a repository's root may be a licence's text: LICENSE*, LICENCE*, COPYING*, or a name with
/// "gpl" in it.
#[must_use]
pub fn may_be_licence(name: &str) -> bool {
    let name = name.to_lowercase();
    ["license", "licence", "copying"].iter().any(|p| name.starts_with(p)) || name.contains("gpl")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, text: &str) -> LicenceFile {
        LicenceFile { path: path.into(), text: text.into() }
    }

    fn spdx_text(id: &str) -> &'static str {
        spdx::license_id(id).expect("a known licence").text()
    }

    #[test]
    fn openhtmltopdfs_notice_grants_lgpl_2_1_or_later() {
        let notice = include_str!("licences/openhtmltopdf-LICENSE");
        let g = grant(notice).unwrap();
        assert_eq!(g, Grant { id: "LGPL-2.1-or-later".into(), text_of: "LGPL-2.1" });
        let beside = [
            file("LICENSE-LGPL-3.txt", spdx_text("LGPL-3.0-only")),
            file("LICENSE-LGPL-2.1.txt", spdx_text("LGPL-2.1-only")),
        ];
        let (g, via) = resolve(notice, &beside).unwrap();
        assert_eq!((g.id.as_str(), via.as_str()), ("LGPL-2.1-or-later", "LICENSE-LGPL-2.1.txt"));
        // Without the licence's own text beside it, the notice alone doesn't count.
        assert!(resolve(notice, &beside[..1]).is_none());
        assert!(resolve(notice, &[]).is_none());
    }

    #[test]
    fn the_fsf_wordings_name_their_licences() {
        let notice = |s: &str| format!("This program is free software: you can redistribute it and/or modify it {s}.");
        let id = |s: &str| grant(&notice(s)).map(|g| g.id);
        assert_eq!(
            id("under the terms of the GNU General Public License as published by the Free Software Foundation, \
                either version 3 of the License, or (at your option) any later version")
            .as_deref(),
            Some("GPL-3.0-or-later")
        );
        assert_eq!(
            id("under the terms of the GNU General Public License as published by the Free Software Foundation; \
                version 2 of the License")
            .as_deref(),
            Some("GPL-2.0-only")
        );
        assert_eq!(
            id("under the terms of the GNU Affero General Public License as published by the Free Software \
                Foundation, version 3 of the License")
            .as_deref(),
            Some("AGPL-3.0-only")
        );
        // A version the GNU licences don't have, another licence's words, or two different grants: none.
        assert_eq!(id("under the terms of the GNU Lesser General Public License, version 2 of the License"), None);
        assert_eq!(id("under the terms of the MIT License"), None);
        let both = format!(
            "{} {}",
            notice("under the terms of the GNU General Public License version 2 of the License"),
            notice("under the terms of the GNU General Public License version 3 of the License")
        );
        assert_eq!(grant(&both), None);
    }

    #[test]
    fn root_files_that_may_be_licence_texts() {
        for name in ["LICENSE", "LICENSE-LGPL-2.1.txt", "licence.md", "COPYING.LESSER", "lgpl-3.0.txt"] {
            assert!(may_be_licence(name), "{name}");
        }
        for name in ["README.md", "pom.xml", "NOTICE"] {
            assert!(!may_be_licence(name), "{name}");
        }
    }
}
