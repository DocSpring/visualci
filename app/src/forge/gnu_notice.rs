//! A licence file that is a GNU licence's notice rather than its text (openhtmltopdf's LICENSE: "you can redistribute
//! it and/or modify it under the terms of the GNU Lesser General Public License as published by the Free Software
//! Foundation, either version 2.1 of the License, or (at your option) any later version", with the licence's text in
//! LICENSE-LGPL-2.1.txt beside it). GitHub says NOASSERTION for such a file, and it isn't any licence word for word.
//!
//! It counts as that GNU licence when the notice grants it in the FSF's own words ([`grant`]) and a file in the
//! repository's root, or one the notice names by its path ([`pointed`]), is the licence's terms word for word ([`same_terms`]). Other sentences in the notice aren't read:
//! the GNU licences forbid further restrictions (GPL-2.0 section 6, LGPL-2.1 section 10, GPL-3.0 and AGPL-3.0 section 7
//! let a recipient remove them), so a restriction written beside the grant can't take it back.

use std::sync::LazyLock;

use super::open_source::LicenceFile;

/// The GNU licence a notice grants: its SPDX id (`LGPL-2.1-or-later`), and the licence whose text goes with it
/// (`LGPL-2.1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grant {
    pub id: String,
    pub text_of: &'static str,
}

/// The grant in a notice's text, in the FSF's wording (any case, punctuation and line breaks): "you can redistribute
/// it and/or modify it under the terms of the GNU [Lesser|Affero] General Public License [as published by the Free
/// Software Foundation], [either] version N of the License[, or (at your option) any later version]", or "... version
/// N as published by the Free Software Foundation". Only above the licence's own text when the file goes on with it
/// (its appendix's sample notice grants nothing), and only in the notice's first [`OPENING`] words. `None` when
/// there's none or two that differ.
#[must_use]
pub fn grant(text: &str) -> Option<Grant> {
    static GRANT: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
            r"you can redistribute it and or modify it under the terms of the gnu (?P<family>lesser |affero )?general public license (?:as published by the free software foundation )?(?:either )?version (?P<version>\d(?: \d)?)(?: of the license(?P<later> or at your option any later version)?| as published by the free software foundation)",
        )
        .expect("a valid pattern")
    });
    // Above a GNU licence's own text, if the file has one: its appendix's sample notice grants nothing.
    let mut words = words(text);
    words.truncate(find(&words, &START, 0).unwrap_or(words.len()));
    // A project's own notice opens its file: a grant further down quotes a bundled library's notice.
    words.truncate(OPENING);
    let words = words.join(" ");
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

/// How far into a notice its grant may start: a project's own FSF notice is its opening paragraph (openhtmltopdf's
/// starts at its 40th word), while a bundled library's notice quoted in another project's licence comes after that
/// project's own terms. A grant that starts within it may run past it.
const OPENING: usize = 160;

/// Where a GNU licence's text starts, after its title: "Everyone is permitted to copy and distribute verbatim copies".
/// Its terms start at the first section, "0." after it: the copyright line, the FSF's address and the preamble differ
/// between copies (an older GPL-2.0 says "Library" for "Lesser", and repeats its title above the terms).
const START: [&str; 3] = ["everyone", "is", "permitted"];
/// Where they end; after it come the "How to Apply These Terms" appendix, whose examples and links differ between
/// copies. LGPL-3.0 has no such line: its terms end where SPDX's copy goes on with GPL-3.0's text ([`GPL3`]).
const END: [&str; 5] = ["end", "of", "terms", "and", "conditions"];
const GPL3: [&str; 9] = ["gnu", "general", "public", "license", "version", "3", "29", "june", "2007"];

fn words(text: &str) -> Vec<String> {
    text.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_string).collect()
}

fn find(words: &[String], pattern: &[&str], from: usize) -> Option<usize> {
    words.get(from..)?.windows(pattern.len()).position(|w| w == pattern).map(|at| at + from)
}

/// A GNU licence's terms in a text, as words: from section 0 after [`START`] to [`END`] inclusive (LGPL-3.0: to the
/// end, or to where GPL-3.0's text starts).
fn terms(text: &str, text_of: &str) -> Option<Vec<String>> {
    let mut w = words(text);
    let start = find(&w, &["0"], find(&w, &START, 0)?)?;
    let end = if text_of == "LGPL-3.0" {
        find(&w, &GPL3, start).unwrap_or(w.len())
    } else {
        find(&w, &END, start)? + END.len()
    };
    w.truncate(end);
    Some(w.split_off(start))
}

/// Whether a file is the GNU licence `text_of`'s terms word for word, as SPDX has them ([`terms`]: the title,
/// copyright and address above them and the appendix below may differ).
#[must_use]
pub fn same_terms(file: &str, text_of: &str) -> bool {
    let Some(licence) = spdx::license_id(&format!("{text_of}-only")) else { return false };
    match (terms(file, text_of), terms(licence.text(), text_of)) {
        (Some(file), Some(licence)) => file == licence,
        _ => false,
    }
}

/// The licence a notice file grants, and the file (itself, or one beside it) that is that licence's terms: `None` when
/// the notice has no grant ([`grant`]) or none of `beside` is its terms ([`same_terms`]).
#[must_use]
pub fn resolve(notice: &LicenceFile, beside: &[LicenceFile]) -> Option<(Grant, String)> {
    let grant = grant(&notice.text)?;
    // The notice's own file may go on with the licence's text.
    let text = std::iter::once(notice).chain(beside).find(|f| same_terms(&f.text, grant.text_of))?;
    Some((grant, text.path.clone()))
}

/// Whether a file in a repository's root may be a licence's text: LICENSE*, LICENCE*, COPYING*, or a name with
/// "gpl" in it.
#[must_use]
pub fn may_be_licence(name: &str) -> bool {
    let name = name.to_lowercase();
    ["license", "licence", "copying"].iter().any(|p| name.starts_with(p)) || name.contains("gpl")
}

/// The most files a notice may point to that are read ([`pointed`]).
const MOST_POINTED: usize = 3;

/// The paths a notice names for its licence's text outside the root: Redmine's "see the `COPYING` file located in the
/// `doc` directory" (`doc/COPYING`), or a path such as `docs/LICENSE-GPL.txt`. Only names [`may_be_licence`] allows,
/// never a link (`https://www.gnu.org/licenses/...`), `..` or an absolute path, and at most [`MOST_POINTED`]. They
/// widen where the text is looked for, not what counts: the file must still be the licence's terms word for word.
#[must_use]
pub fn pointed(text: &str) -> Vec<String> {
    static LINK: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"(?i)\b(?:[a-z][a-z0-9+.-]*://|www\.)\S+").expect("a valid pattern"));
    // "the `COPYING` file located in the `doc` directory" (Redmine's) and "the file COPYING in the doc subdirectory",
    // names quoted, bold or bare
    static IN_DIR: LazyLock<[regex::Regex; 2]> = LazyLock::new(|| {
        let q = r#"[`'"*]*"#;
        let dir = format!(
            r"\s*,?\s+(?:located\s+|found\s+)?in\s+the\s+{q}(?P<dir>[\w./-]+?)/?{q}\s+(?:sub)?(?:directory|folder)"
        );
        [
            regex::Regex::new(&format!(r"(?i){q}(?P<file>[\w.-]+){q}\s+file{dir}")).expect("a valid pattern"),
            regex::Regex::new(&format!(r"(?i)\bfile\s+(?:named\s+|called\s+)?{q}(?P<file>[\w.-]+?){q}{dir}"))
                .expect("a valid pattern"),
        ]
    });
    static PATH: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"(?:^|[^\w./-])(?P<path>[\w.-]+(?:/[\w.-]+)+)").expect("a valid pattern"));
    let text = LINK.replace_all(text, " ");
    let in_dir = IN_DIR.iter().flat_map(|re| re.captures_iter(&text)).map(|c| format!("{}/{}", &c["dir"], &c["file"]));
    let mut paths: Vec<String> = Vec::new();
    for path in in_dir.chain(PATH.captures_iter(&text).map(|c| c["path"].to_string())) {
        let path = path.trim_start_matches("./").trim_end_matches('.').to_string();
        let name = path.rsplit('/').next().unwrap_or_default();
        let safe = !path.starts_with('/') && !path.split('/').any(|s| s == ".." || s.is_empty());
        if safe && path.contains('/') && may_be_licence(name) && !paths.contains(&path) {
            paths.push(path);
            // Enough: a notice of thousands of paths costs no more
            if paths.len() == MOST_POINTED {
                break;
            }
        }
    }
    paths
}

/// The files a notice points to ([`pointed`]) on the repository's default branch.
///
/// # Errors
/// When GitHub can't be reached or refuses.
pub async fn pointed_files(token: &str, repo_api: &str, notice: &LicenceFile) -> laravel::Result<Vec<LicenceFile>> {
    let mut files = Vec::new();
    for path in pointed(&notice.text) {
        files.extend(super::spdx_notice::file_at(token, repo_api, &path).await?);
    }
    Ok(files)
}

/// Read a notice file as its grant ([`resolve`]), or repository `repo`'s as a choice of the GPL in Ruby's shape
/// ([`super::licence_either`]): the licence, and the note's "read from".
#[must_use]
pub fn read(notice: &LicenceFile, beside: &[LicenceFile], repo: Option<&str>) -> Option<(&'static str, String)> {
    let Some((grant, via)) = resolve(notice, beside) else { return super::licence_either::read(notice, beside, repo) };
    Some((spdx::license_id(&grant.id)?.name, format!("the GNU notice in {}, with its text in {via}", notice.path)))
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
    fn a_gnu_licence_is_its_terms_whatever_its_header_and_appendix() {
        assert!(same_terms(include_str!("licences/openhtmltopdf-LICENSE-LGPL-2.1.txt"), "LGPL-2.1"));
        // git's GPL-2.0, with a note above it and the title repeated above the terms.
        assert!(same_terms(include_str!("licences/git-COPYING"), "GPL-2.0"));
        // LGPL-3.0 alone, as projects ship it; SPDX's copy goes on with GPL-3.0's text.
        assert!(same_terms(include_str!("licences/openhtmltopdf-LICENSE-LGPL-3.txt"), "LGPL-3.0"));
        for id in ["GPL-2.0", "GPL-3.0", "LGPL-2.1", "LGPL-3.0", "AGPL-3.0"] {
            assert!(same_terms(spdx_text(&format!("{id}-only")), id), "{id}");
        }
        assert!(!same_terms(include_str!("licences/openhtmltopdf-LICENSE-LGPL-2.1.txt"), "LGPL-3.0"));
        // A changed term isn't the licence.
        let changed = include_str!("licences/openhtmltopdf-LICENSE-LGPL-2.1.txt").replacen(
            "You may charge a fee",
            "You may not charge a fee",
            1,
        );
        assert!(!same_terms(&changed, "LGPL-2.1"));
        // A GNU licence's own text grants nothing by its appendix's sample notice.
        assert_eq!(grant(spdx_text("GPL-3.0-only")), None);
        // A notice with the licence's text after it in the same file: the notice above it counts, with its own file.
        let notice = "Frobber is free software: you can redistribute it and/or modify it under the terms of the GNU \
            General Public License as published by the Free Software Foundation, either version 3 of the License, or \
            (at your option) any later version.";
        let both = file("COPYING", &format!("{notice}\n\n{}", spdx_text("GPL-3.0-only")));
        let (g, via) = resolve(&both, &[]).unwrap();
        assert_eq!((g.id.as_str(), via.as_str()), ("GPL-3.0-or-later", "COPYING"));
    }

    #[test]
    fn redmines_notice_points_to_its_text_in_doc() {
        let notice = file("LICENSE.txt", include_str!("licences/redmine-LICENSE.txt"));
        // The paths it names, not the FSF's link (whose last segment says gpl-2.0)
        assert_eq!(pointed(&notice.text), vec!["doc/COPYING".to_string()]);
        let copying = file("doc/COPYING", include_str!("licences/redmine-COPYING"));
        let (g, via) = resolve(&notice, &[copying]).unwrap();
        assert_eq!((g.id.as_str(), via.as_str()), ("GPL-2.0-or-later", "doc/COPYING"));
        // Without it, the notice alone doesn't count
        assert!(resolve(&notice, &[]).is_none());
        // Nor with another licence's text there, or another version's
        let mit = file("doc/COPYING", spdx_text("MIT"));
        assert!(resolve(&notice, &[mit]).is_none());
        let gpl3 = file("doc/COPYING", spdx_text("GPL-3.0-only"));
        assert!(resolve(&notice, &[gpl3]).is_none());
        // Version 2 only, when the notice says so
        let only = notice.text.replace(
            "; either version 2\nof the License, or (at your option) any later version",
            "; version 2 of the License",
        );
        assert_ne!(only, notice.text, "Redmine's wording changed");
        let only = file("LICENSE.txt", &only);
        let copying = file("doc/COPYING", include_str!("licences/redmine-COPYING"));
        assert_eq!(resolve(&only, &[copying]).map(|(g, _)| g.id).as_deref(), Some("GPL-2.0-only"));
    }

    #[test]
    fn a_notice_points_only_to_licence_files_in_the_repository() {
        assert_eq!(
            pointed("See docs/LICENSE-GPL.txt and ./licenses/COPYING."),
            ["docs/LICENSE-GPL.txt", "licenses/COPYING"]
        );
        assert_eq!(pointed("the `COPYING` file found in the `legal/` folder"), ["legal/COPYING"]);
        for wording in [
            "see the file COPYING in the doc directory",
            "the \"COPYING\" file in the 'doc' directory",
            "the **COPYING** file, located in the doc subdirectory",
            "the file named COPYING in the doc folder",
        ] {
            assert_eq!(pointed(wording), ["doc/COPYING"], "{wording}");
        }
        let none = "see ../../etc/COPYING, /etc/COPYING, https://example.com/x/COPYING, www.gnu.org/licenses/gpl.txt, \
            src/main.rs and doc/README";
        assert!(pointed(none).is_empty(), "{:?}", pointed(none));
        assert_eq!(pointed("a/COPYING b/COPYING c/COPYING d/COPYING").len(), MOST_POINTED);
    }

    #[test]
    fn openhtmltopdfs_notice_grants_lgpl_2_1_or_later() {
        let notice = include_str!("licences/openhtmltopdf-LICENSE");
        let g = grant(notice).unwrap();
        assert_eq!(g, Grant { id: "LGPL-2.1-or-later".into(), text_of: "LGPL-2.1" });
        // The repository's own copies, which differ from SPDX's in their headers and appendices.
        let beside = [
            file("LICENSE-LGPL-3.txt", include_str!("licences/openhtmltopdf-LICENSE-LGPL-3.txt")),
            file("LICENSE-LGPL-2.1.txt", include_str!("licences/openhtmltopdf-LICENSE-LGPL-2.1.txt")),
        ];
        let notice = file("LICENSE", notice);
        let (g, via) = resolve(&notice, &beside).unwrap();
        assert_eq!((g.id.as_str(), via.as_str()), ("LGPL-2.1-or-later", "LICENSE-LGPL-2.1.txt"));
        // Without the licence's own text beside it, the notice alone doesn't count.
        assert!(resolve(&notice, &beside[..1]).is_none());
        assert!(resolve(&notice, &[]).is_none());
    }

    #[test]
    fn the_fsf_wordings_name_their_licences() {
        let notice = |s: &str| format!("This program is free software: you can redistribute it and/or modify it {s}.");
        // A bundled library's own notice, quoted after a proprietary project's terms, isn't the project's grant.
        let terms = "Acme Viewer may be used only by licensees of Acme under their agreement with Acme. ".repeat(10);
        let libfoo = "libfoo is free software; you can redistribute it and/or modify it under the terms of the GNU \
            Lesser General Public License as published by the Free Software Foundation; either version 2.1 of the \
            License, or (at your option) any later version.";
        assert_eq!(grant(&format!("Copyright Acme. All rights reserved.\n\n{terms}\n\n{libfoo}")), None);
        // A project's own notice may have its rights reserved in its copyright line.
        assert_eq!(
            grant(&format!("Copyright (C) 2005 Foo Ltd. All rights reserved.\n\n{libfoo}")).map(|g| g.id).as_deref(),
            Some("LGPL-2.1-or-later")
        );
        // Someone else's code under a GNU licence, or a negation, isn't the FSF's grant.
        assert_eq!(
            grant(
                "This project is proprietary. It bundles libfoo, distributed under the terms of the GNU Lesser General \
                 Public License, version 2.1 of the License, or (at your option) any later version."
            ),
            None
        );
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
        assert_eq!(
            id("under the terms of the GNU General Public License version 2 as published by the Free Software \
                Foundation")
            .as_deref(),
            Some("GPL-2.0-only")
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
