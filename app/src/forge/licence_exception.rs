//! A licence file that is an OSI licence word for word with an exception beside it, above or below (OpenSCAD's
//! COPYING: a CGAL linking exception in a box of asterisks, then the GNU GPLv2). GitHub says NOASSERTION for such a
//! file, and it isn't any licence word for word.
//!
//! It counts (a decision, 6 Dec 2026: an OSI licence with an exception that only grants more permissions counts) when
//! the rest of the file is one of SPDX's licence exceptions, which each grant permissions beyond the licence's (linking
//! with a library, a classpath, a runtime): word for word, but for what SPDX's matching guidelines leave free in
//! them, a link and which word names the work ("this program", "this library"). Lines only of `*`, `-`, `=` or `#`
//! around it are a box. The licence is word for word, or is the FSF's GPLv2 of an older edition (OpenSCAD's has the
//! FSF's old address and "Library" for "Lesser"). Anything else, and it doesn't count.

use std::sync::LazyLock;

use super::open_source::{LicenceFile, detect, osi, words};

/// Markers of struck-out or hidden text: [`super::open_source::detect`]'s.
const HIDDEN: [&str; 5] = ["~", "<del", "<s>", "<strike", "<!--"];

/// Words that name the work an exception is for: one stands for any other.
const WORK: [&str; 4] = ["program", "library", "software", "file"];

/// An exception's words ([`exception_words`]) and its SPDX id.
type Exception = (Vec<String>, &'static str);

/// SPDX's exceptions, and the most words any has.
static EXCEPTIONS: LazyLock<(Vec<Exception>, usize)> = LazyLock::new(|| {
    let list: Vec<Exception> = spdx::identifiers::EXCEPTIONS
        .iter()
        .filter_map(|e| spdx::exception_id(e.name))
        .map(|e| (exception_words(e.text()), e.name))
        .filter(|(w, _)| !w.is_empty())
        .collect();
    let most = list.iter().map(|(w, _)| w.len()).max().unwrap_or(0);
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
    if HIDDEN.iter().any(|m| lower.contains(m)) || !text.is_ascii() {
        return None;
    }
    let text = text.replace('\r', "");
    let lines: Vec<&str> = text.lines().collect();
    let (exceptions, most) = &*EXCEPTIONS;
    // The exception's lines and the licence's: the first lines up to a boxing line, or the last from one, with at most
    // as many words as the longest exception.
    let mut splits = Vec::new();
    let mut count = 0;
    for (at, line) in lines.iter().enumerate() {
        if boxing(line) && count > 0 {
            splits.push((&lines[..at], &lines[at..]));
        }
        count += words(line).len();
        if count > *most {
            break;
        }
    }
    count = 0;
    for at in (0..lines.len()).rev() {
        if boxing(lines[at]) && count > 0 {
            splits.push((&lines[at..], &lines[..at]));
        }
        count += words(lines[at]).len();
        if count > *most {
            break;
        }
    }
    for (exception, licence) in splits {
        let said: Vec<&str> = exception.iter().copied().filter(|l| !boxing(l)).collect();
        let said = exception_words(&said.join("\n"));
        let Some((_, id)) = exceptions.iter().find(|(w, _)| *w == said) else { continue };
        if let Some(licence) = licence_of(&licence.join("\n")) {
            return Some((licence, id));
        }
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
    let mut w = words(text);
    while let Some(at) = w.windows(OLD.len()).position(|x| x == OLD) {
        w.splice(at..at + OLD.len(), NEW.iter().map(|s| (*s).to_string()));
    }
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
