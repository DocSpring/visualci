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
  for (let i = 0; i < count; i++) {
    const button = buttons.nth(i)
    if (!(await button.isVisible())) continue
    await button.focus()
    const tip = page.locator('.tip')
    try {
      await tip.waitFor({ state: 'visible', timeout: 3000 })
    } catch {
      throw new Error(`the Help popover "${await button.getAttribute('aria-label')}" didn't open on focus`)
    }
    const body = (await tip.innerText()).trim()
    const label = (await button.getAttribute('aria-label')) ?? 'help'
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
    await button.blur()
    await page.keyboard.press('Escape')
    await tip.waitFor({ state: 'detached', timeout: 3000 }).catch(() => {})
  }
  return shot
}
