//! What likely made two captures of the same screen differ (sc-12728), as far as their pixels say. Two captures of one
//! commit that differ are an unstable snapshot (`snapshots.unstable`); this names the likely cause, so whoever owns
//! the test knows what to fix. It's a guess from pixel statistics, so it's only ever worded as likely, and it names a
//! cause only when every sizeable region that differs looks the same way: anything less clear gets no cause, and the
//! reviewer reads the general explanation.
//!
//! One cause so far, the one real pairs back: an image that hadn't loaded. In one capture the pixels that differ are a
//! single flat colour (a placeholder or an empty box), and in the other they have detail (the picture). VisualCI's own
//! change-group shot (build 5743 against 5740) caught a thumbnail before it loaded. A video player's buffered bar
//! (docspring/fleetlayer build 5175) is a flat strip on both sides, so it gets no cause. Add another cause only with a
//! real pair that shows it.

use image::RgbaImage;
use serde::{Deserialize, Serialize};

use crate::diff::{DiffOptions, Region, diff};

/// The likely cause of two captures differing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Cause {
    /// One capture shows an empty area where the other has a picture.
    ImageNotLoaded,
}

impl Cause {
    /// Its name in `snapshots.unstable_cause` and the API.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ImageNotLoaded => "image_not_loaded",
        }
    }

    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        (s == "image_not_loaded").then_some(Self::ImageNotLoaded)
    }

    /// What it likely is and how to fix it, in one sentence for a reviewer.
    #[must_use]
    pub const fn advice(self) -> &'static str {
        match self {
            Self::ImageNotLoaded => {
                "Likely an image that hadn't loaded when one capture was taken: wait for images to load before the screenshot."
            }
        }
    }
}

/// A channel difference past this counts the pixel as differing (pixelmatch's exact comparison counts any).
const DIFFERS: u8 = 8;
/// The differing pixels on one side are flat when their brightness spreads this little (5th to 95th percentile).
const FLAT: u8 = 2;
/// ... and detailed when it spreads at least this much.
const DETAILED: u8 = 16;
/// A region with fewer differing pixels than this says nothing either way (a cursor, a stray edge).
const MIN_PIXELS: usize = 256;

/// The likely cause of `a` and `b` (two captures of one screen) differing, if their pixels say clearly.
#[must_use]
pub fn cause(a: &RgbaImage, b: &RgbaImage) -> Option<Cause> {
    if a.dimensions() != b.dimensions() {
        return None;
    }
    let (result, _) = diff(a, b, DiffOptions::EXACT);
    let mut sized = 0;
    for region in &result.regions {
        let Some((spread_a, spread_b)) = spreads(a, b, region) else { continue };
        let not_loaded = (spread_a <= FLAT && spread_b >= DETAILED) || (spread_b <= FLAT && spread_a >= DETAILED);
        if !not_loaded {
            return None;
        }
        sized += 1;
    }
    (sized > 0).then_some(Cause::ImageNotLoaded)
}

/// [`cause`] of two image files. `None` when either isn't an image, or is too large to decode whole
/// ([`crate::diff::decodes_whole`]): a tall full-page screenshot isn't read for a guess.
#[must_use]
pub fn cause_of_files(a: &[u8], b: &[u8]) -> Option<Cause> {
    let fits =
        |bytes: &[u8]| crate::image_hash::dimensions(bytes).is_some_and(|(w, h)| crate::diff::decodes_whole(w, h));
    if !fits(a) || !fits(b) {
        return None;
    }
    let decode = |bytes: &[u8]| image::load_from_memory(bytes).ok().map(|i| i.to_rgba8());
    cause(&decode(a)?, &decode(b)?)
}

/// The brightness spread of the pixels that differ inside `region`, on each side; `None` when too few differ.
fn spreads(a: &RgbaImage, b: &RgbaImage, region: &Region) -> Option<(u8, u8)> {
    let (mut la, mut lb) = (Vec::new(), Vec::new());
    for y in region.y..(region.y + region.height).min(a.height()) {
        for x in region.x..(region.x + region.width).min(a.width()) {
            let (pa, pb) = (a.get_pixel(x, y).0, b.get_pixel(x, y).0);
            if pa.iter().zip(pb).any(|(u, v)| u.abs_diff(v) > DIFFERS) {
                la.push(luma(pa));
                lb.push(luma(pb));
            }
        }
    }
    (la.len() >= MIN_PIXELS).then(|| (spread(&mut la), spread(&mut lb)))
}

fn luma([r, g, b, _]: [u8; 4]) -> u8 {
    let l = (299 * u32::from(r) + 587 * u32::from(g) + 114 * u32::from(b)) / 1000;
    u8::try_from(l).unwrap_or(u8::MAX)
}

/// The 5th to 95th percentile range of `values` (sorted in place).
fn spread(values: &mut [u8]) -> u8 {
    values.sort_unstable();
    let at = |q: usize| values[(values.len() - 1) * q / 100];
    at(95) - at(5)
}

#[cfg(test)]
#[path = "unstable_cause_tests.rs"]
mod tests;
