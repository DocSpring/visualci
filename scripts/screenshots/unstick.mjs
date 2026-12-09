// Shared by capture.mjs and preview-shots.mjs.

/** A full-page shot stitches the page as if the viewport were the whole page tall, so a sticky bar (the settings page's
 * Save bar, the review bar) is drawn wherever the first viewport ended, over the content there. Sticky elements become
 * static (they stay in the flow, at their own place in the page) and fixed ones absolute, so nothing covers anything. */
export async function unstick(page) {
  await page.evaluate(() => {
    for (const el of document.querySelectorAll('body *')) {
      const pos = getComputedStyle(el).position
      if (pos === 'sticky') el.style.setProperty('position', 'static', 'important')
      else if (pos === 'fixed') el.style.setProperty('position', 'absolute', 'important')
    }
  })
  await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))))
}
