// Chromium flags for screenshots that come out the same every run: software rasterising on one thread, one colour
// profile and greyscale text. With the GPU and partial raster, small SVG icons and rounded corners' anti-aliased edges
// came out a shade different from run to run (4 Dec 2026: 28 pixels on the site header's button in a journey).
export const STEADY_RASTER = [
  '--disable-gpu',
  '--force-color-profile=srgb',
  '--disable-partial-raster',
  '--disable-skia-runtime-opts',
  '--disable-lcd-text',
  '--font-render-hinting=none',
  '--num-raster-threads=1',
  // Room for every tile of a whole tall page. A full-page shot of a page with iframes is taken with a viewport as tall
  // as the page (frameViewport, paint.mjs), and Chrome rasterises all of it at once: the staff emails page at 2x is
  // 2880 x 30366, about 350 MB of tiles. Past Chrome's own budget it drops tiles, and the same shot came out with a
  // blank band near y 25,400 in about half the runs (builds 6537 and 6540). With this budget, eleven captures in a row
  // were byte-identical, and every other 2x emails shot held steady over five runs too.
  '--force-gpu-mem-available-mb=4096',
]
