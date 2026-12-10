// /screenshots/: VisualCI's own public gallery (visualci.yml's `gallery`), drawn by the shared gallery library
// (visualci-gallery, clients/gallery). prerender.mjs draws it from production's manifest for the site, and
// scripts/screenshots/capture.mjs from fixed stand-in screens ([`ownManifest`], sample-gallery.mjs): drawn from
// production it would show whatever main had approved when the job ran, and drawn from the run's app screenshots every
// new screen shifted every tile, so the merge queue couldn't settle it.
import { readFile } from 'node:fs/promises'
import { join } from 'node:path'
import { buildModel, load, render } from 'visualci-gallery/render'

import { GALLERY } from './gallery-url.mjs'

// capture.mjs imports ownGallery from outside this package, where Knip doesn't look (an entry outside
// frontend/ is ignored), so it counts it among the unused exports (scripts/ci/unused_exports.txt).

export const GALLERY_MANIFEST = 'https://app.visualci.com/g/docspring/visualci.json'
/** Around the gallery's markup in /screenshots/, so capture.mjs can draw it again from its stand-in screens. */
export const GALLERY_START = '<!-- gallery -->'
export const GALLERY_END = '<!-- /gallery -->'

/** The web app's desktop and phone shots come in two manifest groups (App at 1440, Phone at 390); the page shows each
 * screen once, with both sizes, so they're read as one group. Any other group isn't shown here. */
const GROUPS = { App: '1440', Phone: '390' }

/** `screenshots/app/billing/free` → "Billing, free"; `screenshots/app/dashboard` → "Dashboard". */
function screenTitle(key) {
  const words = { ci: 'CI', api: 'API', cli: 'CLI', pdf: 'PDF', json: 'JSON', html: 'HTML', github: 'GitHub', gitlab: 'GitLab', circleci: 'CircleCI', rspec: 'RSpec', vitest: 'Vitest', jest: 'Jest', insta: 'insta', syrupy: 'syrupy', buildkite: 'Buildkite' }
  const word = (w) => w.split('-').map((p) => words[p] ?? p).join(' ')
  const parts = key.split('/').filter((p, i) => !(i === 0 && p === 'screenshots'))
  if (parts[0] === 'app') parts.shift()
  const title = parts.map(word).join(', ')
  return title.charAt(0).toUpperCase() + title.slice(1)
}

/** The page's gallery from a manifest: its model, its screens' keys, how many screenshots it shows, and its markup.
 * Each screen's title and description are visualci.yml's (`gallery.entries`, in the manifest); [`screenTitle`] names
 * only a screen that has none there. */
function galleryOf(manifest) {
  const items = manifest.groups.filter((g) => g.name in GROUPS).flatMap((g) => g.items)
  const shown = { ...manifest, groups: [{ name: 'App', title: 'The web app', items }] }
  const keys = buildModel(shown).groups.flatMap((g) => g.screens.map((sc) => sc.key))
  // A screen's own images only: `app/org`'s key must not take `app/org/settings`' title.
  const entryTitle = (key) => items.find((i) => i.title && i.name.slice(0, i.name.lastIndexOf('/')) === key)?.title
  const titleOf = (key) => entryTitle(key) ?? screenTitle(key)
  const model = buildModel(shown, {
    title: null,
    credit: false,
    newBadges: false,
    screens: Object.fromEntries(keys.filter((key) => !entryTitle(key)).map((key) => [key, { title: screenTitle(key) }])),
    order: [...keys].sort((a, b) => titleOf(a).localeCompare(titleOf(b))),
  })
  return { model, keys, shots: items.length, html: render(model) }
}

/** [`galleryOf`] production's manifest. load() retries, then fails the build naming the URL, so the site never ships
 * without its screenshots. */
export async function productionGallery() {
  let manifest = null
  const keep = async (url, init) => {
    const res = await fetch(url, init)
    if (!res.ok) return res
    manifest = await res.json()
    return new Response(JSON.stringify(manifest))
  }
  await load({ manifest: GALLERY_MANIFEST, fetch: keep })
  return galleryOf(manifest)
}

/** A PNG's width and height, from its IHDR chunk. */
function pngSize(bytes, file) {
  if (bytes.length < 24 || bytes.toString('latin1', 12, 16) !== 'IHDR') throw new Error(`${file} isn't a PNG`)
  return { width: bytes.readUInt32BE(16), height: bytes.readUInt32BE(20) }
}

/** The gallery manifest of a run's own screenshots (capture.mjs's stand-ins), as production's would list them once approved: `shots` are
 * their names under `dir` (`app/billing/free/1440-light-2x`). Only what the page draws from: names, sizes and URLs, in
 * name order, with no dates, hashes or byte counts, so the same screenshots always make the same page. A screenshot
 * the run didn't take fails it: the page is never drawn from production, or from part of the app. */
async function ownManifest(dir, shots) {
  const groups = Object.keys(GROUPS).map((name) => ({ name, items: [] }))
  for (const shot of [...shots].sort()) {
    const width = shot.split('/').at(-1).split('-')[0]
    const group = groups.find((g) => GROUPS[g.name] === width)
    if (!group) continue
    const file = join(dir, `${shot}.png`)
    const bytes = await readFile(file).catch(() => {
      throw new Error(`/screenshots/ shows ${shot}, which this run didn't take (${file})`)
    })
    const name = `screenshots/${shot}`
    group.items.push({ name, platform: 'chrome-linux', url: `${GALLERY}/${name}.png`, ...pngSize(bytes, file) })
  }
  return { project: 'docspring/visualci', groups }
}

/** /screenshots/'s gallery markup from a run's own screenshots (capture.mjs's stand-ins) ([`ownManifest`]), for capture.mjs. */
export async function ownGallery(dir, shots) {
  return galleryOf(await ownManifest(dir, shots)).html
}
