// Each Help popover a page shows (the "?" beside a heading or field), opened and shot on its own: a popover's text is
// UI text like any other, and unshot.mjs fails on text no screenshot shows (sc-12747). capture.mjs calls shootHelps on
// each page's 1440-light shot, and writeHelps once every page is done.
//
// A popover's name is where it lives, never its text, so a copy edit shows as a changed snapshot with its history:
// `help/<page>/<key>/1440-light.png`. The key is the button's label (`About who can approve`), or for the default
// "What is this?" the field or heading it explains. The page is the first, by name, of those showing that popover with
// that text, so the name doesn't depend on which worker reached it first.
import { mkdir, writeFile } from 'node:fs/promises'
import { join } from 'node:path'

// Room for the arrow below (or above) the box, which a crop to the box alone cuts in half
const PAD = 10

const slug = (text) =>
  text
    .toLowerCase()
    .replace(/^about /, '')
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-|-$/g, '')
    .slice(0, 48)

/** Each Help button's key on the page: its label, else the field or heading around it. Runs in the page. */
function keys() {
  return [...document.querySelectorAll('.help-btn')].map((button) => {
    const label = button.getAttribute('aria-label') ?? ''
    if (label && label !== 'What is this?') return label
    const around =
      button.closest('.field-label')?.querySelector('label') ??
      button.closest('h1, h2, h3, h4, legend, summary, th, dt')
    if (!around) return 'help'
    return around.textContent.replace(around.querySelector('.help')?.textContent ?? '', '').trim()
  })
}

/** Open each visible, enabled Help popover on the page and offer its shot to `found` (shared by the run's workers),
 * which holds, for each popover and text, the shot from the first page by name. */
export async function shootHelps(page, name, found) {
  const buttons = page.locator('.help-btn')
  const pageKeys = await page.evaluate(keys)
  // Radix marks an open popover delayed-open or instant-open; a closing one stays in the page while it fades
  const tips = page.locator('.tip')
  const tip = page.locator('.tip[data-state$="open"]')
  const used = new Map()
  for (let i = 0; i < pageKeys.length; i++) {
    const button = buttons.nth(i)
    // A field that's off (in a disabled fieldset) disables its "?" too: another page shows it on
    if (!(await button.isVisible()) || (await button.isDisabled())) continue
    let key = slug(pageKeys[i]) || 'help'
    used.set(key, (used.get(key) ?? 0) + 1)
    if (used.get(key) > 1) key += `-${used.get(key)}`
    try {
      await tips.first().waitFor({ state: 'detached', timeout: 5000 })
      await button.focus()
      await tip.waitFor({ state: 'visible', timeout: 5000 })
    } catch (e) {
      throw new Error(`the Help popover "${pageKeys[i]}" didn't open on focus: ${e.message.split('\n')[0]}`, { cause: e })
    }
    const body = (await tip.innerText()).trim()
    const id = `${key}\n${body}`
    if (!found.has(id) || name < found.get(id).page) {
      // Its opening animation done, the arrow placed
      await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))))
      const box = await tip.boundingBox()
      const clip = { x: box.x - PAD, y: box.y - PAD, width: box.width + 2 * PAD, height: box.height + 2 * PAD }
      const png = await page.screenshot({ clip, animations: 'disabled', caret: 'hide' })
      // Another worker may have offered an earlier page meanwhile
      if (!found.has(id) || name < found.get(id).page) found.set(id, { page: name, key, png, body })
    }
    await page.keyboard.press('Escape')
    await button.blur()
  }
}

/** Write the popovers' shots, and their text for unshot.mjs, each named after the page it was taken on. */
export async function writeHelps(found, out, text) {
  const names = new Set()
  for (const { page, key, png, body } of found.values()) {
    const name = `help/${page.replace(/^app\//, '')}/${key}`
    if (names.has(name)) throw new Error(`two Help popovers on ${page} would both be ${name}`)
    names.add(name)
    await mkdir(join(out, name), { recursive: true })
    await writeFile(join(out, `${name}/1440-light.png`), png)
    if (text) {
      await mkdir(join(text, name), { recursive: true })
      await writeFile(join(text, `${name}/1440-light.txt`), body)
    }
  }
  return found.size
}
