// Shared by the screenshot scripts (capture.mjs, journeys.mjs).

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
