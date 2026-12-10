// The gallery's thumbnails in a browser that can't show WebP (Safari before 16, on macOS 10.15 and earlier): every
// .thumb.webp request fails, and each card must show its original (data-src-full) in its place, never its description
// (.vg-missing). Checked both ways an image can fail: before the gallery hydrates (the markup's own requests) and after.
// gallery-touch.mjs runs it, with its `open`.

const shown = (page) =>
  page.$$eval('.vg-panel:not([hidden]) .vg-card .vg-img', (els) =>
    els
      .filter((el) => el.offsetParent !== null)
      .map((el) => ({
        tag: el.tagName,
        src: el.getAttribute('src'),
        full: el.getAttribute('data-src-full'),
        loaded: el.tagName === 'IMG' && el.complete && el.naturalWidth > 0,
      })),
  )

/** Waits for the markup's own WebP requests to have failed, so hydrate finds them broken already. */
const webpFailed = (page) =>
  page.waitForFunction(() => {
    const webp = [...document.querySelectorAll('img.vg-img')].filter((i) => i.getAttribute('src').endsWith('.thumb.webp') && i.offsetParent !== null)
    return webp.length > 0 && webp.every((i) => i.complete && i.naturalWidth === 0)
  })

export async function checkWebpFallback(browserType, launch, open) {
  const browser = await browserType.launch(launch)
  const rows = []
  try {
    for (const when of ['before hydrate', 'after hydrate']) {
      const ctx = await browser.newContext({ viewport: { width: 1440, height: 900 } })
      const early = when === 'before hydrate'
      const page = await open(ctx, 'thumbs', { fails: /\.thumb\.webp$/, failAfter: early ? 0 : 800, before: early ? webpFailed : null })
      await page.waitForFunction(() =>
        [...document.querySelectorAll('.vg-panel:not([hidden]) .vg-card .vg-img')]
          .filter((el) => el.offsetParent !== null)
          .every((el) => el.tagName !== 'IMG' || (el.complete && !el.getAttribute('src').endsWith('.thumb.webp'))),
      ).catch(() => {})
      const imgs = await shown(page)
      await ctx.close()
      const thumbs = imgs.filter((i) => i.full)
      const bad = imgs.filter((i) => i.tag !== 'IMG' || !i.loaded)
      const name = `${browserType.name()} ${when}`
      if (bad.length) throw new Error(`webp fallback (${name}): ${JSON.stringify(bad)} didn't fall back to the original`)
      if (!thumbs.length) throw new Error(`webp fallback (${name}): no card with a thumbnail on show`)
      if (thumbs.some((i) => i.src !== i.full)) throw new Error(`webp fallback (${name}): ${JSON.stringify(thumbs)}`)
      rows.push({ browser: browserType.name(), when, thumbs: thumbs.length })
    }
    return rows
  } finally {
    await browser.close()
  }
}
