// Each Help popover a page shows (the "?" beside a heading or field), opened and shot on its own: a popover's text is
// UI text like any other, and unshot.mjs fails on text no screenshot shows (sc-12747). capture.mjs calls shootHelps on
// each page's 1440-light shot, and writeHelps once every page is done.
//
// A popover's name is what it is, never its text, so a copy edit shows as a changed snapshot with its history:
// `help/<key>/1440-light.png`. The key is the button's label (`About who can approve`), or for the default "What is
// this?" the field or heading it explains. The page it's shown on isn't in the name: adding a shot of another page
// that shows it would rename it. When one key has several texts in the run (one popover per repository row, or two
// pages' "Threshold"), each is named by the words only it has. The shot itself is from the first page, by name,
// showing that popover with that text, so it doesn't depend on which worker reached it first.
import { mkdir, writeFile } from 'node:fs/promises'
import { join } from 'node:path'

// Room for the arrow below (or above) the box, which a crop to the box alone cuts in half
const PAD = 10

// A key never holds a number: a heading's count (`Within tolerance 1`) changes with the data
export const slug = (text) =>
  text
    .toLowerCase()
    .replace(/^about /, '')
    .replace(/\d+/g, ' ')
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-|-$/g, '')
    .slice(0, 48)

/** A popover's text with its data masked: texts that differ only in numbers (`covers all 2`, `covers all 4`) or in a
 * branch or file name (`later builds on cli-help`) are one popover showing different data, shot once. */
export const template = (text) => text.replace(/[\w.@]+(?:[-/][\w.@]+)+/g, '…').replace(/\d+/g, '#')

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

/** For one key's different texts in the run (one popover per repository row, or the same label on several pages), a
 * name for each from the words fewest of the others share (`read`, `write`), up to four in the text's order, never a
 * counter: a row's place on the page changes with the data. */
export function variants(texts) {
  // Every word, not slug's first 48 characters: what differs is often at the end
  const words = texts.map((t) => [...new Set(t.toLowerCase().replace(/\d+/g, ' ').split(/[^a-z0-9]+/).filter(Boolean))])
  const shared = (x) => words.filter((w) => w.includes(x)).length
  const names = words.map((w) => {
    const rare = w.filter((x) => shared(x) < texts.length)
    const fewest = Math.min(...rare.map(shared))
    // The rarest words first, then the next rarest, until four
    const picked = [...rare].sort((a, b) => shared(a) - shared(b) || w.indexOf(a) - w.indexOf(b)).slice(0, 4)
    return rare.length && fewest < texts.length ? w.filter((x) => picked.includes(x)).join('-') : 'help'
  })
  if (new Set(names).size !== names.length)
    throw new Error(`Help popovers with the same label differ in a way no name can say: ${JSON.stringify(texts)}`)
  return names
}

/** Open each visible, enabled Help popover on the page and offer its shot to `found` (shared by the run's workers),
 * which holds, for each popover and text, the shot from the first page by name. A popover shown in several rows with
 * the same text is shot once. */
export async function shootHelps(page, name, found) {
  const buttons = page.locator('.help-btn')
  const pageKeys = await page.evaluate(keys)
  // Radix marks an open popover delayed-open or instant-open; a closing one stays in the page while it fades
  const tips = page.locator('.tip')
  const tip = page.locator('.tip[data-state$="open"]')
  const shots = new Map()
  for (let i = 0; i < pageKeys.length; i++) {
    const button = buttons.nth(i)
    // A field that's off (in a disabled fieldset) disables its "?" too: another page shows it on
    if (!(await button.isVisible()) || (await button.isDisabled())) continue
    // Behind an open modal dialog (Delete's confirmation) the page is inert and can't take focus: the page without
    // the dialog shows those
    if (await button.evaluate((b) => !!document.querySelector('dialog:modal') && !b.closest('dialog:modal'))) continue
    const key = slug(pageKeys[i]) || 'help'
    try {
      await tips.first().waitFor({ state: 'detached', timeout: 5000 })
      await button.focus()
      await tip.waitFor({ state: 'visible', timeout: 5000 })
    } catch (e) {
      throw new Error(`the Help popover "${pageKeys[i]}" didn't open on focus: ${e.message.split('\n')[0]}`, { cause: e })
    }
    const body = (await tip.innerText()).trim()
    const id = `${key}\n${template(body)}`
    if (!shots.has(id) && (!found.has(id) || name < found.get(id).page)) {
      // Its opening animation done, the arrow placed
      await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))))
      const box = await tip.boundingBox()
      const clip = { x: box.x - PAD, y: box.y - PAD, width: box.width + 2 * PAD, height: box.height + 2 * PAD }
      shots.set(id, { key, body, png: await page.screenshot({ clip, animations: 'disabled', caret: 'hide' }) })
    } else if (!shots.has(id)) shots.set(id, { key, body, png: null })
    await page.keyboard.press('Escape')
    await button.blur()
  }
  for (const [id, { key, body, png }] of shots) {
    // Another worker may have offered an earlier page meanwhile
    if (png && (!found.has(id) || name < found.get(id).page)) found.set(id, { page: name, key, png, body })
  }
}

/** Write the popovers' shots, and their text for unshot.mjs, each named by its key (and what tells its text apart from
 * the key's other texts). */
export async function writeHelps(found, out, text) {
  const byKey = Map.groupBy(found.values(), (s) => s.key)
  for (const [key, group] of byKey) {
    // Named from the text with its data masked, so a branch or a count never ends up in a name
    const names = group.length > 1 ? variants(group.map((s) => template(s.body))) : ['']
    for (const [j, { png, body }] of group.entries()) {
      const name = names[j] ? `help/${key}/${names[j]}` : `help/${key}`
      if (/-\d+(\/|$)/.test(name)) throw new Error(`${name}: a Help shot's name never ends in a number, which moves with the data`)
      await mkdir(join(out, name), { recursive: true })
      await writeFile(join(out, `${name}/1440-light.png`), png)
      if (text) {
        await mkdir(join(text, name), { recursive: true })
        await writeFile(join(text, `${name}/1440-light.txt`), body)
      }
    }
  }
  return found.size
}
