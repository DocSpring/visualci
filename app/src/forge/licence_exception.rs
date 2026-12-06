//! A licence file that is an OSI licence word for word with an exception beside it, above or below (OpenSCAD's
//! COPYING: a CGAL linking exception in a box of asterisks, then the GNU GPLv2). GitHub says NOASSERTION for such a
//! file, and it isn't any licence word for word.
//!
//! It counts (a decision, 6 Dec 2026: an OSI licence with an exception that only grants more permissions counts) when
//! the rest of the file is one of the SPDX licence exceptions in [`ALLOWED`], beside a licence it's written for: each
//! only grants permissions beyond the licence's (linking with a library, a classpath, a runtime). Not every SPDX
//! exception does (FreeRTOS's forbids publishing benchmarks), so the list is reviewed, not SPDX's. Word for word, but
//! for what SPDX's matching guidelines leave free in them, a link and which word names the work ("this program",
//! "this library"). Lines only of `*`, `-`, `=` or `#`
//! around it are a box. The licence is word for word, or is the FSF's GPLv2 of an older edition (OpenSCAD's has the
//! FSF's old address and "Library" for "Lesser"). Anything else, and it doesn't count.

use std::sync::LazyLock;

use super::open_source::{LicenceFile, detect, osi, words};

/// Markers of struck-out or hidden text: [`super::open_source::detect`]'s.
const HIDDEN: [&str; 5] = ["~", "<del", "<s>", "<strike", "<!--"];

/// The SPDX exceptions that only grant more, each with the licences it's written for (an id's prefix).
const ALLOWED: [(&str, &[&str]); 21] = [
    ("CGAL-linking-exception", &["GPL-"]),
    ("Classpath-exception-2.0", &["GPL-2.0"]),
    ("GCC-exception-2.0", &["GPL-2.0"]),
    ("GCC-exception-3.1", &["GPL-3.0"]),
    ("Autoconf-exception-2.0", &["GPL-2.0"]),
    ("Autoconf-exception-3.0", &["GPL-3.0"]),
    ("Bison-exception-2.2", &["GPL-"]),
    ("Font-exception-2.0", &["GPL-"]),
    ("GPL-3.0-linking-exception", &["GPL-3.0"]),
    ("GPL-3.0-linking-source-exception", &["GPL-3.0"]),
    ("Libtool-exception", &["GPL-"]),
    ("Linux-syscall-note", &["GPL-2.0"]),
    ("Universal-FOSS-exception-1.0", &["GPL-", "LGPL-", "AGPL-"]),
    ("OpenJDK-assembly-exception-1.0", &["GPL-2.0"]),
    ("eCos-exception-2.0", &["GPL-2.0"]),
    ("LGPL-3.0-linking-exception", &["LGPL-3.0"]),
    ("OCaml-LGPL-linking-exception", &["LGPL-"]),
    ("Qt-LGPL-exception-1.1", &["LGPL-2.1"]),
    ("WxWindows-exception-3.1", &["LGPL-2.0", "LGPL-2.1"]),
    ("LLVM-exception", &["Apache-2.0"]),
    ("Swift-exception", &["Apache-2.0"]),
];

/// The most bytes and lines a file may have, and the most places tried as the split between exception and licence.
const MAX_BYTES: usize = 256 * 1024;
const MAX_LINE: usize = 8 * 1024;
const MAX_SPLITS: usize = 4;

/// Words that name the work an exception is for: one stands for any other.
const WORK: [&str; 4] = ["program", "library", "software", "file"];

/// An exception's words ([`exception_words`]), its SPDX id and the licences it's for.
type Exception = (Vec<String>, &'static str, &'static [&'static str]);

/// [`ALLOWED`]'s texts, and the most words any has.
static EXCEPTIONS: LazyLock<(Vec<Exception>, usize)> = LazyLock::new(|| {
    let list: Vec<Exception> = ALLOWED
        .iter()
        .filter_map(|(id, licences)| spdx::exception_id(id).map(|e| (exception_words(e.text()), e.name, *licences)))
        .filter(|(w, _, _)| !w.is_empty())
        .collect();
    let most = list.iter().map(|(w, _, _)| w.len()).max().unwrap_or(0);
    (list, most)
});

/// An exception's words as they're compared: without links, and with the work named one way.
fn exception_words(text: &str) -> Vec<String> {
    static LINK: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"\(?(?:https?://|www\.)[^\s)]*\)?").expect("a valid pattern"));
    words(&LINK.replace_all(text, " "))
        .into_iter()
        .map(|w| if WORK.contains(&w.as_str()) { WORK[0].to_string() } else { w })
        .collect()
}

/// Whether `line` is part of a box: only `*`, `-`, `=`, `#` and spaces, or blank.
fn boxing(line: &str) -> bool {
    line.chars().all(|c| matches!(c, '*' | '-' | '=' | '#') || c.is_whitespace())
}

/// The OSI licence and the exception the file holds, or `None`.
#[must_use]
pub fn parts(text: &str) -> Option<(&'static str, &'static str)> {
    let lower = text.to_lowercase();
    if HIDDEN.iter().any(|m| lower.contains(m)) || !text.is_ascii() || text.len() > MAX_BYTES {
        return None;
    }
    let text = text.replace('\r', "");
    let lines: Vec<&str> = text.lines().collect();
    if lines.iter().any(|l| l.len() > MAX_LINE) {
        return None;
    }
    let (exceptions, most) = &*EXCEPTIONS;
    // The exception's lines and the licence's: the first lines up to where a run of boxing lines starts, or the last
    // from where one ends, with at most as many words as the longest exception, a few places each way.
    let mut splits = Vec::new();
    let (mut count, mut tried) = (0, 0);
    for (at, line) in lines.iter().enumerate() {
        if boxing(line) && count > 0 && at > 0 && !boxing(lines[at - 1]) {
            splits.push((&lines[..at], &lines[at..]));
            tried += 1;
        }
        count += words(line).len();
        if count > *most || tried == MAX_SPLITS {
            break;
        }
    }
    (count, tried) = (0, 0);
    for at in (0..lines.len()).rev() {
        if boxing(lines[at]) && count > 0 && at + 1 < lines.len() && !boxing(lines[at + 1]) {
            splits.push((&lines[at + 1..], &lines[..=at]));
            tried += 1;
        }
        count += words(lines[at]).len();
        if count > *most || tried == MAX_SPLITS {
            break;
        }
    }
    // The first place an exception is found decides: the rest must be a licence it's written for.
    for (exception, licence) in splits {
        let said: Vec<&str> = exception.iter().copied().filter(|l| !boxing(l)).collect();
        let said = exception_words(&said.join("\n"));
        let Some((_, id, written_for)) = exceptions.iter().find(|(w, _, _)| *w == said) else { continue };
        let licence = licence_of(&licence.join("\n"))?;
        return written_for.iter().any(|p| licence.starts_with(p)).then_some((licence, *id));
    }
    None
}

/// The FSF's GPLv2 as it hands it out (gnu.org's gpl-2.0.txt; git's COPYING has it). SPDX's copy differs from it in
/// a few words of its appendix, so a project's copy of it isn't SPDX's word for word.
const FSF_GPL2: &str = include_str!("licences/fsf-gpl-2.0.txt");

/// A text's words as an edition of the FSF's GPLv2 has them: older copies have the FSF's earlier address, and call
/// the LGPL the "Library" General Public License.
fn gpl2_words(text: &str) -> Vec<String> {
    const OLD: [&str; 10] = ["59", "temple", "place", "suite", "330", "boston", "ma", "02111", "1307", "usa"];
    const NEW: [&str; 10] = ["51", "franklin", "street", "fifth", "floor", "boston", "ma", "02110", "1301", "usa"];
    let w = words(text);
    let mut out = Vec::with_capacity(w.len());
    let mut at = 0;
    while at < w.len() {
        if w.get(at..at + OLD.len()).is_some_and(|x| x == OLD) {
            out.extend(NEW.iter().map(|s| (*s).to_string()));
            at += OLD.len();
        } else {
            out.push(w[at].clone());
            at += 1;
        }
    }
    let mut w = out;
    for at in 1..w.len() {
        if w[at] == "library" && w[at - 1] == "gnu" && w.get(at + 1).is_some_and(|n| n == "general") {
            w[at] = "lesser".to_string();
        }
    }
    w
}

/// The OSI licence a text is: word for word ([`detect`]), or the FSF's own GPLv2, of any edition ([`gpl2_words`]).
fn licence_of(text: &str) -> Option<&'static str> {
    if let Some(found) = detect(text).filter(|f| f.exact && osi(f.id)) {
        return Some(found.id);
    }
    static FSF: LazyLock<Vec<String>> = LazyLock::new(|| gpl2_words(FSF_GPL2));
    (gpl2_words(text) == *FSF).then(|| spdx::license_id("GPL-2.0-only").map(|l| l.name)).flatten()
}

/// The licence `file` holds with an exception beside it, and where it was read from.
#[must_use]
pub fn read(file: &LicenceFile) -> Option<(&'static str, String)> {
    let (licence, exception) = parts(&file.text)?;
    Some((licence, format!("{}, with the {exception}", file.path)))
}

#[cfg(test)]
#[path = "licence_exception_tests.rs"]
mod tests;
