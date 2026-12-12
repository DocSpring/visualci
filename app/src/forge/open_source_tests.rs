//! Tests of [`super`]: whether a project is open source.

use super::*;
use serde_json::json;

#[test]
fn a_public_repository_with_an_osi_licence_is_open_source() {
    let s = Status::of(&json!({ "private": false, "visibility": "public", "license": { "spdx_id": "MIT" } }), None);
    assert!(s.repository_public && s.open_source);
    let s = Status::of(&json!({ "private": false, "license": { "spdx_id": "BUSL-1.1" } }), None);
    assert!(s.repository_public && !s.open_source && s.note.contains("BUSL-1.1"));
    let s = Status::of(&json!({ "private": false, "license": null }), None);
    assert!(!s.open_source);
    assert_eq!(s.note, "GitHub finds no licence in its repository, and VisualCI found no licence file to read.");
    let s = Status::of(&json!({ "private": true, "license": { "spdx_id": "MIT" } }), None);
    assert!(!s.repository_public && !s.open_source);
    let s = Status::of(&json!({ "private": false, "visibility": "internal" }), None);
    assert!(!s.repository_public);
}

fn read(path: &str, text: &str) -> Read {
    LicenceFile { path: path.into(), text: text.into() }.read().expect("the licence texts load")
}

const MIT: &str = "MIT License\n\nCopyright (c) 2021 Jane Doe\n\nPermission is hereby granted, free of charge, \
    to any person obtaining a copy of this software and associated documentation files (the \"Software\"), to \
    deal in the Software without restriction, including without limitation the rights to use, copy, modify, \
    merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the \
    Software is furnished to do so, subject to the following conditions:\n\nThe above copyright notice and this \
    permission notice shall be included in all copies or substantial portions of the Software.\n\nTHE SOFTWARE \
    IS PROVIDED \"AS IS\", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE \
    WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE \
    AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF \
    CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER \
    DEALINGS IN THE SOFTWARE.\n";

/// pdfmake's LICENSE is MIT with a two-line copyright, and GitHub says NOASSERTION for it: read from the file, it's
/// open source. Only a word-for-word licence counts: one with changed terms scores as high against its original.
#[test]
fn a_licence_github_cant_name_is_read_from_its_file() {
    let noassertion = json!({ "private": false, "license": { "key": "other", "spdx_id": "NOASSERTION" } });
    assert!(needs_file(&noassertion));
    assert!(!needs_file(&json!({ "private": false, "license": { "spdx_id": "MIT" } })));
    assert!(!needs_file(&json!({ "private": false, "license": { "spdx_id": "BUSL-1.1" } })));
    assert!(!needs_file(&json!({ "private": true, "license": { "spdx_id": "NOASSERTION" } })));

    let pdfmake = read("LICENSE", include_str!("licences/pdfmake-LICENSE"));
    assert_eq!((pdfmake.found.id, pdfmake.found.exact), ("MIT", true), "{pdfmake:?}");
    let s = Status::of(&noassertion, Some(&pdfmake));
    assert!(s.repository_public && s.open_source, "{s:?}");
    assert_eq!(s.note, "Public, MIT, read from LICENSE.");

    // Word for word, whatever the notices above it.
    for text in [
        MIT.to_string(),
        MIT.replace("Jane Doe", "Jane Doe\nCopyright (c) 2023 John Roe and contributors"),
        MIT.replacen("MIT License", "The MIT License (MIT)", 1),
        MIT.replace("Jane Doe", "Acme, Inc. <legal@acme.example> (https://acme.example). All rights reserved."),
        MIT.replace("Copyright (c) 2021 Jane Doe", "Copyright © 2014–present, Jane Doe and contributors"),
        MIT.replace("Copyright (c) 2021 Jane Doe", "Copyright © 2010-2026 three.js authors"),
        MIT.replace("Copyright (c) 2021 Jane Doe", "Copyright (c) 2018-present, Yuxi (Evan) You and Vue contributors"),
        MIT.replace("Copyright (c) 2021 Jane Doe", "Copyright (c) Isaac Z. Schlueter and Contributors"),
        MIT.replace("Copyright (c) 2021 Jane Doe", "Copyright (c) 2020 Acme(R) and Acme (R) Inc."),
        MIT.replace("Copyright (c) 2021 Jane Doe", "Copyright 2020 (c) Acme (C)"),
        MIT.replace(
            "Copyright (c) 2021 Jane Doe",
            "Copyright (c) 2008-2011, AQR Capital Management, LLC, Lambda Foundry, Inc. and PyData Development Team",
        ),
        MIT.split("\n\n").collect::<Vec<_>>().join("\n\n\n"),
    ] {
        let found = read("LICENSE", &text).found;
        assert_eq!((found.id, found.exact), ("MIT", true), "{text}");
    }

    // A changed licence scores high against its original, but isn't it.
    for (changed, text) in [
        ("non-commercial", MIT.replace("free of charge,", "free of charge, for non-commercial purposes only,")),
        ("no selling", MIT.replace(", and/or sell", " and/or")),
        ("a line of terms above it", format!("Non-commercial use only.\n\n{MIT}")),
        ("a sentence after it", format!("{MIT}\nThe Software may not be used for commercial purposes.\n")),
        ("terms as a title", format!("Licensed for non-commercial use only.\n\n{MIT}")),
        ("terms in a licence line", format!("Licence: MIT, except commercial use\n\n{MIT}")),
        ("terms in the copyright line", MIT.replace("Jane Doe", "Acme. Commercial use is prohibited.")),
        ("terms with a year", format!("Until 2030 no commercial use is permitted at all.\n{MIT}")),
        ("a title of terms", format!("No commercial use permitted under this license\n\n{MIT}")),
        ("a copyright line after it", format!("{MIT}\nCopyright 2024: no military use.\n")),
        ("a sentence in the copyright line", MIT.replace("Jane Doe", "Acme. Free for individuals, companies pay.")),
        ("a motto in the copyright line", MIT.replace("Jane Doe", "Acme. Don't be evil.")),
        ("terms in brackets in the copyright line", MIT.replace("2021 Jane Doe", "2024 Acme (noncommercial only)")),
        ("terms in brackets under the copyright line", MIT.replace("Jane Doe", "Jane Doe\n2024 Acme (personal use)")),
        (
            "a clause in the copyright line",
            MIT.replace("Jane Doe", "Acme - individuals exclusively; corporations need a separate written agreement"),
        ),
        (
            "terms under the copyright line",
            MIT.replace("Jane Doe", "Jane Doe\n2030 hobbyists exclusively, corporations excluded"),
        ),
        (
            "a struck-out right",
            MIT.replace(
                "merge, publish, distribute, sublicense, and/or sell",
                "~~merge, publish, distribute, sublicense, and/or sell~~",
            ),
        ),
        ("words of terms in the name", MIT.replace("Jane Doe", "Acme, individuals exclusively, corporations excluded")),
        ("terms after Co.", MIT.replace("Jane Doe", "Acme Co. Individuals exclusively.")),
        ("terms as a years line", MIT.replace("Jane Doe", "Jane Doe\n2030 corporations excluded")),
        ("a single-tilde strike", MIT.replace("and/or sell", "~and/or sell~")),
        ("a hidden right", MIT.replace("and/or sell", "<!-- and/or sell -->")),
        ("(not) as a list marker", MIT.replace("to deal in the Software", "\n(not) to deal in the Software")),
        (
            "a long copyright line",
            MIT.replace(
                "Jane Doe",
                "Acme: this software may not be used by any company, agency or person for any commercial \
                 purpose of any kind whatsoever",
            ),
        ),
    ] {
        let r = read("LICENSE", &text);
        assert!(r.found.id == "MIT" && r.found.score > 0.9 && !r.found.exact, "{changed}: {r:?}");
        let s = Status::of(&noassertion, Some(&r));
        assert!(!s.open_source, "{changed}: {s:?}");
        assert!(
            s.note.starts_with(
                "GitHub can't tell which licence its repository has (it says NOASSERTION), and its LICENSE isn't \
                 word for word a licence VisualCI knows (nearest: MIT, "
            ),
            "{}",
            s.note
        );
    }

    // Apache-2.0 as projects ship it, with or without the appendix; a BSD licence with `*` bullets.
    let apache = spdx::license_id("Apache-2.0").unwrap().text();
    let without_appendix = &apache[..apache.find("APPENDIX").unwrap()];
    for text in [apache, without_appendix] {
        let found = read("LICENSE", text).found;
        assert_eq!((found.id, found.exact), ("Apache-2.0", true), "{found:?}");
    }
    let bsd = spdx::license_id("BSD-3-Clause")
        .unwrap()
        .text()
        .replace("Copyright (c) <year> <owner>.", "Copyright (c) 2019, Acme Inc.\nAll rights reserved.");
    for text in [bsd.clone(), bsd.replace("\n1. ", "\n* ").replace("\n2. ", "\n* ").replace("\n3. ", "\n* ")] {
        let found = read("LICENSE", &text).found;
        assert_eq!((found.id, found.exact), ("BSD-3-Clause", true), "{text}");
    }

    // Text that's no licence.
    let s = Status::of(&noassertion, Some(&read("COPYING", "All rights reserved. Ask before using this.")));
    assert!(!s.open_source && s.note.contains("its COPYING isn't word for word"), "{}", s.note);
    let s = Status::of(&noassertion, None);
    assert_eq!(
        s.note,
        "GitHub can't tell which licence its repository has (it says NOASSERTION), and VisualCI found no licence \
         file to read."
    );
}

/// BSD-4-Clause isn't OSI-approved (its advertising clause), named by GitHub or not.
#[test]
fn bsd_4_clause_is_not_open_source() {
    assert!(!osi("BSD-4-Clause"));
    let s = Status::of(&json!({ "private": false, "license": { "spdx_id": "BSD-4-Clause" } }), None);
    assert!(!s.open_source, "{s:?}");
    assert!(!osi("BSD-3-Clause-Clear"));
    assert!(osi("BSD-3-Clause") && osi("Apache-2.0") && osi("ISC"));
}

/// openhtmltopdf's LICENSE is a notice granting LGPL-2.1-or-later, with the licence's text beside it: open source.
#[test]
fn a_gnu_notice_with_its_licence_beside_it_is_open_source() {
    let noassertion = json!({ "private": false, "license": { "key": "other", "spdx_id": "NOASSERTION" } });
    let notice = LicenceFile { path: "LICENSE".into(), text: include_str!("licences/openhtmltopdf-LICENSE").into() };
    let beside = [
        LicenceFile {
            path: "LICENSE-LGPL-2.1.txt".into(),
            text: include_str!("licences/openhtmltopdf-LICENSE-LGPL-2.1.txt").into(),
        },
        LicenceFile {
            path: "LICENSE-LGPL-3.txt".into(),
            text: include_str!("licences/openhtmltopdf-LICENSE-LGPL-3.txt").into(),
        },
    ];
    let read = notice.read_with(&beside, None, None).expect("the licence texts load");
    let s = Status::of(&noassertion, Some(&read));
    assert!(s.open_source, "{s:?}");
    assert_eq!(
        s.note,
        "Public, LGPL-2.1-or-later, read from the GNU notice in LICENSE, with its text in LICENSE-LGPL-2.1.txt."
    );
    // The notice alone isn't a licence.
    let s = Status::of(&noassertion, Some(&notice.read().expect("the licence texts load")));
    assert!(!s.open_source, "{s:?}");
}

/// OpenPDF's LICENSE.md is a summary naming `MPL-2.0 OR LGPL-2.1+`, with the licences' texts in a module's resources:
/// open source, by the LGPL's text (its MPL-2.0.txt leaves out section 10.4 and Exhibit B).
#[test]
fn an_spdx_summary_with_its_licences_texts_in_the_repository_is_open_source() {
    let noassertion = json!({ "private": false, "license": { "key": "other", "spdx_id": "NOASSERTION" } });
    let summary = LicenceFile { path: "LICENSE.md".into(), text: include_str!("licences/openpdf-LICENSE.md").into() };
    let texts = [
        LicenceFile {
            path: "openpdf-core/src/main/resources/META-INF/MPL-2.0.txt".into(),
            text: include_str!("licences/openpdf-MPL-2.0.txt").into(),
        },
        LicenceFile {
            path: "openpdf-core/src/main/resources/META-INF/LGPL-2.1.md".into(),
            text: include_str!("licences/openpdf-LGPL-2.1.md").into(),
        },
    ];
    let read = summary.read_with(&texts, None, None).expect("the licence texts load");
    let s = Status::of(&noassertion, Some(&read));
    assert!(s.open_source, "{s:?}");
    assert_eq!(
        s.note,
        "Public, LGPL-2.1-or-later, read from the SPDX expression MPL-2.0 OR LGPL-2.1+ in LICENSE.md, with texts in \
         openpdf-core/src/main/resources/META-INF/LGPL-2.1.md."
    );
    // The summary alone isn't a licence: VisualCI's note before this change.
    let s = Status::of(&noassertion, Some(&summary.read().expect("the licence texts load")));
    assert!(!s.open_source, "{s:?}");
}

#[test]
fn a_fork_without_a_licence_file_names_its_parents_licence() {
    let fork = |parent_licence: serde_json::Value| {
        json!({
            "private": false, "license": null, "fork": true, "default_branch": "v3",
            "parent": { "full_name": "antvis/L7", "license": parent_licence },
        })
    };
    let s = Status::of(&fork(json!({ "spdx_id": "MIT" })), None);
    assert!(s.repository_public && !s.open_source, "only its own licence counts");
    assert_eq!(
        s.note,
        "antvis/L7 is MIT, but this fork's v3 branch has no licence file. Add antvis/L7's licence file to v3."
    );
    let mut no_branch = fork(json!({ "spdx_id": "MIT" }));
    no_branch.as_object_mut().unwrap().remove("default_branch");
    let note = Status::of(&no_branch, None).note;
    assert_eq!(note, "antvis/L7 is MIT, but this fork has no licence file. Add antvis/L7's licence file to the fork.");
    // A parent GitHub names no licence for, or a repository that isn't a fork: the note as before
    for repo in [fork(json!({ "spdx_id": "NOASSERTION" })), fork(serde_json::Value::Null)] {
        assert!(Status::of(&repo, None).note.starts_with("GitHub finds no licence"), "{repo}");
    }
    let mut not_fork = fork(json!({ "spdx_id": "MIT" }));
    not_fork["fork"] = json!(false);
    assert!(Status::of(&not_fork, None).note.starts_with("GitHub finds no licence"));
}
