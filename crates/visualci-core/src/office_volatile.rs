//! Values LibreOffice writes afresh on every save of an unchanged document, blanked before an Office document's parts
//! are hashed ([`super::fingerprint`], sc-12780). None of them changes what the document draws:
//!
//! - `<a:fld id="{…}">`: the ID of a field (a slide number, a date) in a PPTX's slide masters and layouts, a new random
//!   GUID on every export.
//! - `Rsid` and `RsidRoot` in an ODT's `settings.xml`: the editing session's random ID, kept for change tracking.
//!
//! The rest of `settings.xml` stays in the hash: its compatibility flags change how the document is laid out.

use std::io::Write;

/// Each value's start, and the byte that ends it. Every start begins with `<` and holds no other `<`, which
/// [`Blanking`] relies on to find them in one pass.
const VOLATILE: [(&[u8], u8); 3] = [
    (b"<a:fld id=\"", b'"'),
    (b"<config:config-item config:name=\"Rsid\" config:type=\"int\">", b'<'),
    (b"<config:config-item config:name=\"RsidRoot\" config:type=\"int\">", b'<'),
];

/// The longest value blanked. A longer one isn't one of these values, and is hashed as it is.
const MAX_VALUE: usize = 64;

/// A writer that passes its bytes on to `inner` with each [`VOLATILE`] value left out, and counts the bytes it was
/// given. A value's start may arrive split across writes. Call [`Blanking::finish`] once the part is written.
pub(super) struct Blanking<W: Write> {
    inner: W,
    /// The bytes given, before blanking.
    pub(super) read: u64,
    /// A `<` and what followed it, while it could still be the start of a value.
    start: Vec<u8>,
    /// Inside a value: the byte that ends it, and the value's bytes so far.
    value: Option<(u8, Vec<u8>)>,
}

impl<W: Write> Blanking<W> {
    pub(super) fn new(inner: W) -> Self {
        Self { inner, read: 0, start: Vec::new(), value: None }
    }

    /// The writer, once anything held back is passed on: the start of a value the part ended in, or a value it never
    /// closed.
    pub(super) fn finish(mut self) -> std::io::Result<W> {
        self.inner.write_all(&self.start)?;
        if let Some((_, value)) = self.value.take() {
            self.inner.write_all(&value)?;
        }
        Ok(self.inner)
    }

    fn take(&mut self, mut buf: &[u8]) -> std::io::Result<()> {
        while !buf.is_empty() {
            if let Some((end, value)) = &mut self.value {
                match buf.iter().position(|b| b == end) {
                    Some(at) if value.len() + at <= MAX_VALUE => {
                        self.value = None;
                        buf = &buf[at..];
                    }
                    Some(at) => {
                        let value = self.value.take().map(|(_, v)| v).unwrap_or_default();
                        self.inner.write_all(&value)?;
                        self.inner.write_all(&buf[..at])?;
                        buf = &buf[at..];
                    }
                    None if value.len() + buf.len() <= MAX_VALUE => {
                        value.extend_from_slice(buf);
                        return Ok(());
                    }
                    None => {
                        let value = self.value.take().map(|(_, v)| v).unwrap_or_default();
                        self.inner.write_all(&value)?;
                        self.inner.write_all(buf)?;
                        return Ok(());
                    }
                }
            } else if self.start.is_empty() {
                let Some(at) = buf.iter().position(|&b| b == b'<') else {
                    return self.inner.write_all(buf);
                };
                self.inner.write_all(&buf[..at])?;
                self.start.push(b'<');
                buf = &buf[at + 1..];
            } else {
                let byte = buf[0];
                buf = &buf[1..];
                self.start.push(byte);
                if let Some(&(_, end)) = VOLATILE.iter().find(|(start, _)| *start == self.start.as_slice()) {
                    self.inner.write_all(&self.start)?;
                    self.start.clear();
                    self.value = Some((end, Vec::new()));
                } else if !VOLATILE.iter().any(|(start, _)| start.starts_with(&self.start)) {
                    // Not a value's start. A `<` that broke it may begin one.
                    let again = byte == b'<';
                    let held = if again { &self.start[..self.start.len() - 1] } else { &self.start[..] };
                    self.inner.write_all(held)?;
                    self.start.clear();
                    if again {
                        self.start.push(b'<');
                    }
                }
            }
        }
        Ok(())
    }
}

impl<W: Write> Write for Blanking<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.read += buf.len() as u64;
        self.take(buf)?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

#[cfg(test)]
#[path = "office_volatile_tests.rs"]
mod tests;
