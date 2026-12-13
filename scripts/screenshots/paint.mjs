// Shared by the screenshot scripts (capture.mjs, journeys.mjs, report-shots.mjs, local-app-screens.mjs): bringing a
// page to a steady state before its shot.

/** Every image decoded the same way before a shot: switched to `decoding="sync"` and each `decode()` awaited. The app's
 * images are `decoding="async"`, and Chromium drew a decoded image's edge a shade different from one still decoding,
 * so a rounded frame's corners varied between runs (10 Dec 2026, local-report/image: 36 px). */
export async function decodeImages(page) {
  // Loaded ones only: decode() on a lazy image that hasn't loaded never settles, and the shot would hang
  await page.evaluate(() =>
    Promise.all(
      [...document.images]
        .filter((img) => img.complete)
        .map((img) => {
          img.decoding = 'sync'
          return img.decode().catch(() => {})
        }),
    ),
  )
}

/** A loaded image below the first screen (lazy, decoding="async") isn't painted in a full-page shot until it has been
 * on screen: the landing page's gallery figure came out an empty frame. Each image is brought on screen, given a
 * moment and decoded, then the page goes back to the top. In capture.mjs, run last, after `unstick`. */
export async function paint(page) {
  await page.evaluate(async () => {
    for (const img of document.images) {
      // Hidden ones (the other theme's copy) and those on the first screen need nothing
      if (!img.getClientRects().length || img.getBoundingClientRect().bottom <= window.innerHeight) continue
      img.decoding = 'sync'
      // The window only: scrollIntoView also scrolls the image's own frame (a thumbnail's overflow: hidden box), and the
      // shot then showed another part of the picture
      window.scrollTo(0, img.getBoundingClientRect().top + window.scrollY - window.innerHeight / 2)
      await new Promise((r) => setTimeout(r, 250))
      await img.decode().catch(() => {})
    }
    window.scrollTo(0, 0)
  })
  await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))))
}

/** Waits until the page's height has held for five frames in a row (a list re-rendering after a refetch). */
export async function steadyHeight(page) {
  await page.waitForFunction(
    () =>
      new Promise((resolve) => {
        let last = -1
        let same = 0
        const tick = () => {
          const h = document.documentElement.scrollHeight
          same = h === last ? same + 1 : 0
          last = h
          if (same >= 5) resolve(true)
          else requestAnimationFrame(tick)
        }
        requestAnimationFrame(tick)
      }),
    null,
    { timeout: 10000 },
  )
}

/** Every image on the page loaded (lazy ones switched to eager) and decoded. A shot calls it again after its clicks,
 * hint or action: what those render (a change group's thumbnails, opened by a click) loads only then. */
export async function loadImages(page) {
  // Lazy images below the fold (or hidden by the other theme) never load on their own: load them all now, so a full-page
  // shot doesn't catch them half-loaded.
  const pending = await page.evaluate(async () => {
    await document.fonts.ready
    const waits = [...document.images].map((img) => {
      img.loading = 'eager'
      if (img.complete) return null
      return new Promise((resolve) => {
        img.addEventListener('load', resolve, { once: true })
        img.addEventListener('error', resolve, { once: true })
      })
    })
    const timeout = new Promise((resolve) => setTimeout(() => resolve('timeout'), 10_000))
    const result = await Promise.race([Promise.all(waits), timeout])
    return result === 'timeout' ? [...document.images].filter((i) => !i.complete).map((i) => i.src) : []
  })
  if (pending.length) throw new Error(`images still loading after 10s: ${pending.join(', ')}`)
  await decodeImages(page)
}
