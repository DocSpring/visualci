// What runs in the page before a screenshot, shared by @visualci-com/playwright (page.evaluate) and @visualci-com/cypress (its
// support file, in the browser). Self-contained: Playwright sends the function's source to the page.

/** The waits between captures while two in a row differ, for clients that capture in the browser (Cypress). */
export { SETTLE_WAITS_MS } from './steady.js'

/**
 * Wait for the page's images: lazy ones load now (a full-page shot otherwise shows them blank in one run and loaded in
 * the next), every image finishes loading (or fails) and is decoded, for at most `timeout` ms, then two frames pass so
 * they're painted. `doc` is the page's document: Cypress's support code runs in another frame than the app's.
 */
export async function settleImages(timeout = 10_000, doc: Document = document): Promise<void> {
  const view = doc.defaultView ?? window
  const images = Array.from(doc.images)
  for (const img of images) {
    if (img.loading === 'lazy') img.loading = 'eager'
    img.decoding = 'sync'
  }
  const loaded = (img: HTMLImageElement) =>
    img.complete
      ? Promise.resolve()
      : new Promise<void>((done) => {
          img.addEventListener('load', () => done(), { once: true })
          img.addEventListener('error', () => done(), { once: true })
        })
  const all = Promise.all(images.map((img) => loaded(img).then(() => img.decode().catch(() => {}))))
  await Promise.race([all, new Promise((done) => view.setTimeout(done, timeout))])
  await new Promise((done) => view.requestAnimationFrame(() => view.requestAnimationFrame(done)))
}
