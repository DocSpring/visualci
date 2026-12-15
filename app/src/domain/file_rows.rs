//! Image files read a row at a time ([`Rows`]), for the checks that compare parts of two pages' pixels (matching
//! approvals, change keys): only a row of each file is held, however tall the page.

use visualci_core::diff::Region;
use visualci_core::image_hash::{Rows, RowsFailed, lock_whole_decodes};

/// An image file's rows, read by `read` a row at a time ([`Rows`]); `None` when it isn't an image or `read` finds
/// nothing. A file the streaming decoder gives up on part-way is read again decoded whole, one such decode at a time in
/// the process, as `read` starts over.
pub(crate) fn read_rows<T>(file: &[u8], read: impl Fn(&mut Rows<'_>) -> Result<Option<T>, RowsFailed>) -> Option<T> {
    let whole = (!Rows::streams(file)).then(lock_whole_decodes);
    let mut rows = Rows::open(file).ok()?;
    match read(&mut rows) {
        Ok(found) => found,
        Err(RowsFailed) => {
            drop(rows);
            let _whole = whole.unwrap_or_else(lock_whole_decodes);
            read(&mut Rows::decoded(file).ok()?).ok().flatten()
        }
    }
}

/// Two image files' rows, read side by side by `read`, as [`read_rows`] reads one.
pub(crate) fn read_pair<T>(
    a: &[u8],
    b: &[u8],
    read: impl Fn(&mut Rows<'_>, &mut Rows<'_>) -> Result<Option<T>, RowsFailed>,
) -> Option<T> {
    let whole = (!Rows::streams(a) || !Rows::streams(b)).then(lock_whole_decodes);
    let (Ok(mut ra), Ok(mut rb)) = (Rows::open(a), Rows::open(b)) else { return None };
    match read(&mut ra, &mut rb) {
        Ok(found) => found,
        Err(RowsFailed) => {
            drop((ra, rb));
            let _whole = whole.unwrap_or_else(lock_whole_decodes);
            let (Ok(mut ra), Ok(mut rb)) = (Rows::decoded(a), Rows::decoded(b)) else { return None };
            read(&mut ra, &mut rb).ok().flatten()
        }
    }
}

/// Each region's pixels in an image file, a row at a time from the top: `each` gets `start`'s copy, the region's index
/// and its pixels in that row (RGBA), and the result is what `each` made of them. Only a row is held, however large the
/// regions. `None` when the file isn't an image or a region reaches past its edge.
pub(crate) fn fold_region_rows<S: Clone>(
    file: &[u8],
    regions: &[Region],
    start: &S,
    each: impl Fn(&mut S, usize, &[u8]),
) -> Option<S> {
    read_rows(file, |rows| {
        let bottom = regions.iter().map(|r| r.y.saturating_add(r.height)).max().unwrap_or(0);
        if bottom > rows.height() || regions.iter().any(|r| r.x.saturating_add(r.width) > rows.width()) {
            return Ok(None);
        }
        let mut state = start.clone();
        for y in 0..bottom {
            let row = rows.next_row()?;
            for (i, r) in regions.iter().enumerate().filter(|(_, r)| y >= r.y && y < r.y + r.height) {
                each(&mut state, i, &row[r.x as usize * 4..(r.x + r.width) as usize * 4]);
            }
        }
        Ok(Some(state))
    })
}
