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
]
