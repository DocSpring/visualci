// Each Help popover a page shows (the "?" beside a heading or field), opened and shot on its own: a popover's text is
// UI text like any other, and unshot.mjs fails on text no screenshot shows (sc-12747). capture.mjs calls it on each
// page's 1440-light shot. A popover is shot once a run, as `help/<its label>-<a hash of its text>/1440-light.png`, so
// its name stays the same whichever page shows it first.
import { createHash } from 'node:crypto'
import { mkdir, writeFile } from 'node:fs/promises'
import { dirname, join } from 'node:path'
import { saveShotText } from './shot-text.mjs'

const slug = (text) =>
  text
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-|-$/g, '')
    .slice(0, 40)

/** Open and shoot each visible Help popover on the page that `taken` (shared by the run's workers) hasn't had yet. */
export async function shootHelps(page, { out, text, taken, steady }) {
  const buttons = page.locator('.help-btn')
  const count = await buttons.count()
  let shot = 0
  // Radix marks an open popover delayed-open or instant-open; a closing one stays in the page while it fades
  const tips = page.locator('.tip')
  const tip = page.locator('.tip[data-state$="open"]')
  for (let i = 0; i < count; i++) {
    const button = buttons.nth(i)
    // A field that's off (in a disabled fieldset) disables its "?" too: another page shows it on
    if (!(await button.isVisible()) || (await button.isDisabled())) continue
    const label = (await button.getAttribute('aria-label')) ?? 'help'
    try {
      await tips.first().waitFor({ state: 'detached', timeout: 5000 })
      await button.focus()
      await tip.waitFor({ state: 'visible', timeout: 5000 })
    } catch (e) {
      throw new Error(`the Help popover "${label}" didn't open on focus: ${e.message.split('\n')[0]}`, { cause: e })
    }
    const body = (await tip.innerText()).trim()
    const name = `help/${slug(label)}-${createHash('sha256').update(body).digest('hex').slice(0, 8)}`
    if (!taken.has(name)) {
      taken.add(name)
      // Its opening animation done, the arrow placed
      await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))))
      const file = join(out, `${name}/1440-light.png`)
      await mkdir(dirname(file), { recursive: true })
      await writeFile(file, await steady.capture(() => tip.screenshot({ animations: 'disabled', caret: 'hide' }), name))
      if (text) await saveShotText(page, join(text, `${name}/1440-light.txt`), tip)
      shot++
    }
    await page.keyboard.press('Escape')
    await button.blur()
  }
  return shot
}
