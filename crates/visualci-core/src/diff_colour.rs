//! pixelmatch's colour maths: a pixel blended onto white, and the YIQ distance between two.

use image::Rgba;

fn blend(c: f64, a: f64) -> f64 {
    255.0 + (c - 255.0) * a
}

fn rgb2y(r: f64, g: f64, b: f64) -> f64 {
    r * 0.298_895_31 + g * 0.586_622_47 + b * 0.114_482_23
}
fn rgb2i(r: f64, g: f64, b: f64) -> f64 {
    r * 0.595_977_99 - g * 0.274_176_10 - b * 0.321_801_89
}
fn rgb2q(r: f64, g: f64, b: f64) -> f64 {
    r * 0.211_470_17 - g * 0.522_617_11 + b * 0.311_146_94
}

/// pixelmatch's colour delta: squared YIQ distance, negative when the first pixel is brighter. With `y_only`, just
/// the brightness difference.
pub(crate) fn color_delta(p1: Rgba<u8>, p2: Rgba<u8>, y_only: bool) -> f64 {
    if p1 == p2 {
        return 0.0;
    }
    let [r1, g1, b1, a1] = p1.0.map(f64::from);
    let [r2, g2, b2, a2] = p2.0.map(f64::from);
    let (r1, g1, b1) = if a1 < 255.0 {
        let a = a1 / 255.0;
        (blend(r1, a), blend(g1, a), blend(b1, a))
    } else {
        (r1, g1, b1)
    };
    let (r2, g2, b2) = if a2 < 255.0 {
        let a = a2 / 255.0;
        (blend(r2, a), blend(g2, a), blend(b2, a))
    } else {
        (r2, g2, b2)
    };
    let y1 = rgb2y(r1, g1, b1);
    let y2 = rgb2y(r2, g2, b2);
    let y = y1 - y2;
    if y_only {
        return y;
    }
    let i = rgb2i(r1, g1, b1) - rgb2i(r2, g2, b2);
    let q = rgb2q(r1, g1, b1) - rgb2q(r2, g2, b2);
    let delta = 0.5053 * y * y + 0.299 * i * i + 0.1957 * q * q;
    if y1 > y2 { -delta } else { delta }
}
