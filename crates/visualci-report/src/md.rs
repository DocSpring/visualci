//! Every value the comment interpolates goes through here (security review F13 to F15): a snapshot's name, a
//! project's, an error, a reviewer's note and every URL may come from a fork's pull request, and the comment is
//! posted as the VisualCI App.

/// A name longer than this many characters is cut, with an ellipsis.
pub const MAX_VALUE: usize = 200;
/// A reviewer's note or an error is cut at this many: they say more than a name.
pub const MAX_LONG: usize = 1_000;

/// `s` cut to `max` characters, its control characters and line breaks made spaces.
fn clean(s: &str, max: usize) -> String {
    let mut out: String = s.chars().take(max).map(|c| if c.is_control() { ' ' } else { c }).collect();
    if s.chars().nth(max).is_some() {
        out.push('…');
    }
    out
}

/// Plain text: HTML's `<`, `>` and `&` as entities, Markdown's punctuation escaped, and `@` and `#` followed by a
/// zero-width joiner, so a name can't mention a team or link an issue; `://` and `www.` are broken the same way, so
/// GitHub doesn't link a bare address.
#[must_use]
pub fn text(s: &str) -> String {
    text_up_to(s, MAX_VALUE)
}

/// [`text`] for a reviewer's note or an error, cut at [`MAX_LONG`] characters.
#[must_use]
pub fn long_text(s: &str) -> String {
    text_up_to(s, MAX_LONG)
}

fn text_up_to(s: &str, max: usize) -> String {
    let mut out = String::new();
    for (i, c) in clean(s, max).chars().enumerate() {
        match c {
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '&' => out.push_str("&amp;"),
            '@' | '#' => {
                out.push(c);
                out.push('\u{200d}');
            }
            // GitHub's math reads `$` even escaped or as an entity: its documented escape is a span
            '$' => out.push_str("<span>$</span>"),
            '\\' | '`' | '*' | '_' | '[' | ']' | '(' | ')' | '|' | '~' | '!' => {
                out.push('\\');
                out.push(c);
            }
            // At the start of a line (a review's note) these begin a list or a heading's underline.
            '-' | '+' | '=' if i == 0 => {
                out.push('\\');
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    out.replace("://", ":\u{200d}//").replace("www.", "www\u{200d}.").replace("WWW.", "WWW\u{200d}.")
}

/// A code span: fenced with more backticks than the longest run in `s`, so nothing in it ends the span. In a table
/// cell (`in_table`), `|` is escaped too, since GitHub splits a row's cells before it reads code spans.
#[must_use]
pub fn code(s: &str, in_table: bool) -> String {
    let s = clean(s, MAX_VALUE);
    let (mut run, mut longest) = (0, 0);
    for c in s.chars() {
        run = if c == '`' { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    let fence = "`".repeat(longest + 1);
    let s = if in_table { s.replace('|', "\\|") } else { s };
    let pad = if s.starts_with('`') || s.ends_with('`') { " " } else { "" };
    format!("{fence}{pad}{s}{pad}{fence}")
}

/// `url` when it's safe in `[text](url)` and `<img src="url">`: https (http only to this machine, for development
/// and tests, where GitHub never loads it), and none of the characters that would end the link or the attribute.
#[must_use]
pub fn link(url: &str) -> Option<&str> {
    if url.chars().any(|c| c.is_whitespace() || c.is_control() || "\"'<>()[]`|\\".contains(c)) {
        return None;
    }
    let parsed = url::Url::parse(url).ok()?;
    let local = matches!(parsed.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    let fits = parsed.scheme() == "https" || (parsed.scheme() == "http" && local);
    (fits && parsed.host_str().is_some() && parsed.username().is_empty() && parsed.password().is_none()).then_some(url)
}

/// The URL of `relative` (`files/0001/home-new.png`) under `base` (a checked [`link`] with no query), each of its
/// segments percent-encoded but for RFC 3986's unreserved characters. `None` for an empty, `.` or `..` segment, or a
/// base that isn't a [`link`].
#[must_use]
pub fn join(base: &str, relative: &str) -> Option<String> {
    let parsed = url::Url::parse(link(base)?).ok()?;
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return None;
    }
    let mut out = base.trim_end_matches('/').to_string();
    for segment in relative.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return None;
        }
        out.push('/');
        for b in segment.bytes() {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                out.push(char::from(b));
            } else {
                out.push_str(&format!("%{b:02X}"));
            }
        }
    }
    link(&out).map(str::to_owned)
}
