// Shared by capture.mjs, preview-shots.mjs and journeys.mjs.

/** A full-page shot stitches the page as if the viewport were the whole page tall, so a sticky bar (the settings page's
 * Save bar, the review bar) is drawn wherever the first viewport ended, over the content there. Sticky elements become
 * static (they stay in the flow, at their own place in the page) and fixed ones absolute, so nothing covers anything. */
export async function unstick(page) {
  await page.evaluate(() => {
    for (const el of document.querySelectorAll('body *')) {
      const pos = getComputedStyle(el).position
      if (pos !== 'sticky' && pos !== 'fixed') continue
      el.dataset.unstuck = el.style.getPropertyValue('position')
      el.style.setProperty('position', pos === 'sticky' ? 'static' : 'absolute', 'important')
    }
  })
  await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))))
}

/** Undoes `unstick`, for a page that goes on after its shot (a journey's next step). */
export async function restick(page) {
  await page.evaluate(() => {
    for (const el of document.querySelectorAll('[data-unstuck]')) {
      el.style.setProperty('position', el.dataset.unstuck)
      delete el.dataset.unstuck
    }
  })
}
