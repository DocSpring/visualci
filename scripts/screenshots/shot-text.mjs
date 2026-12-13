// The text a screenshot shows, saved beside the capture (capture.mjs --text) for unshot.mjs, which fails on UI text no
// screenshot shows (sc-12747).
import { mkdir, writeFile } from 'node:fs/promises'
import { dirname } from 'node:path'

/** The text the page shows as it was shot, for unshot.mjs: what's rendered (innerText, open menus and tooltips
 * included, as CSS cases it), the visible fields' placeholders and values, and SVG text. Runs in the page. */
function shownText() {
  const shown = (el) => el.checkVisibility?.({ visibilityProperty: true, opacityProperty: true }) ?? true
  const parts = [document.body.innerText]
  for (const el of document.querySelectorAll('input, textarea')) {
    if (!shown(el)) continue
    if (el.placeholder) parts.push(el.placeholder)
    if (el.value && !['hidden', 'password'].includes(el.type)) parts.push(el.value)
  }
  for (const el of document.querySelectorAll('svg text')) if (shown(el)) parts.push(el.textContent)
  return parts.join('\n')
}

/** The page's shown text, or only `element`'s (a popover shot on its own), written to `file`. */
export async function saveShotText(page, file, element) {
  await mkdir(dirname(file), { recursive: true })
  await writeFile(file, element ? await element.innerText() : await page.evaluate(shownText))
}
