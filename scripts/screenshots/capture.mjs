// VisualCI's own screenshots: the landing page, the docs home and the app, against app/ seeded with
// `visualci-app screenshots:seed` (app/src/domain/demo.rs). Each page is taken at 1440 and 390 px
// wide, light and dark, as `<page>/<width>-<theme>.png` under the output folder, for `visualci upload`.
//
//   node capture.mjs [--base-url http://127.0.0.1:5151] [--out out/shots] [--only <substring>[,<substring>...]] [--scale 1|2] [--text <dir>]
// --text saves the text each 1x shot shows (<dir>/<name>/<variant>.txt) for unshot.mjs, which fails on UI text no
// screenshot shows.
//
// Pages must come out the same on every run of unchanged code (`node stable.mjs` checks): the browser's clock is frozen
// at the seed's NOW, animations and transitions are off, and each shot waits for the network, fonts and images.
import { showHosts } from './public-hosts.mjs'
import { appendFile, mkdir, readFile, writeFile } from 'node:fs/promises'
import { dirname, join } from 'node:path'
import { chromium } from 'playwright'

import { GALLERY } from '../../frontend/scripts/gallery-url.mjs'
import { GALLERY_END, GALLERY_START, ownGallery as drawGallery } from '../../frontend/scripts/screenshots-gallery.mjs'
import { CHANGELOG_UNTIL, NOW, pages, scalesOf, signInEmail } from './pages.mjs'
import { saveShotText } from './shot-text.mjs'
import { shootHelps, writeHelps } from './help-shots.mjs'
import { frameViewport, loadImages, paint } from './paint.mjs'
import { STEADY_RASTER } from './raster.mjs'
import { busy, settler } from './settle.mjs'
import { SAMPLE_SHOTS, isSample, writeSamples } from './sample-gallery.mjs'
import { SAMPLE_PDFS } from './sample-pdfs.mjs'
import { unstick } from './unstick.mjs'
import { refuseCrashed } from './crashed.mjs'
import { answerKey, routeReads } from './shot-reads.mjs'

const GALLERY_PATH = new URL(GALLERY).pathname

// `html:root` outranks a single-class rule such as the app's reduced-motion `.spinner { animation: … !important }`
const NO_MOTION = `html:root *, html:root *::before, html:root *::after {
  animation: none !important; transition: none !important; caret-color: transparent !important;
  scroll-behavior: auto !important;
}`

/** The changelog without the days after `until`: each day is an `<h2 id="YYYY-MM-DD">` and what follows it up to the
 * next day's. Fails when the page has no day left, or none was dropped and none is `until` (the layout changed). */
async function changelogUntil(page, until) {
  const kept = await page.evaluate((until) => {
    const days = [...document.querySelectorAll('h2[id]')].filter((h) => /^\d{4}-\d{2}-\d{2}$/.test(h.id))
    for (const h of days.filter((d) => d.id > until)) {
      while (h.nextElementSibling && !(h.nextElementSibling.tagName === 'H2' && h.nextElementSibling.id)) h.nextElementSibling.remove()
      h.remove()
    }
    return days.filter((d) => d.id <= until).length
  }, until)
  if (!kept) throw new Error(`changelog: no day on or before ${until} on the page`)
}

/** Where the gallery's stand-in screens are written (`sample-gallery.mjs`): beside the run's shots, never among them. */
const samplesDir = (out) => join(dirname(out), 'gallery-samples')

/** /screenshots/'s gallery markup, drawn from the fixed stand-in screens ([`SAMPLE_SHOTS`]). */
async function ownGallery(out) {
  await writeSamples(samplesDir(out))
  return drawGallery(samplesDir(out), SAMPLE_SHOTS)
}

function args() {
  const out = { baseUrl: 'http://127.0.0.1:5151', out: 'out/shots', only: null, scale: null, text: null }
  const argv = process.argv.slice(2)
  for (let i = 0; i < argv.length; i++) {
    const key = argv[i].replace(/^--/, '').replace(/-(\w)/g, (_, c) => c.toUpperCase())
    if (!(key in out)) throw new Error(`unknown option ${argv[i]}`)
    out[key] = argv[++i]
  }
  if (out.scale !== null && !['1', '2'].includes(out.scale)) throw new Error(`--scale ${out.scale}: 1 or 2`)
  return out
}

async function settle(page, shot) {
  await page.waitForLoadState('networkidle')
  await loadImages(page)
  await page.waitForLoadState('networkidle')
  // Loading states that outlast network idle (a query retrying) would make a flaky shot: wait them out.
  await page.waitForFunction((sel) => !document.querySelector(sel), busy(shot), { timeout: 15_000 })
  // Two frames, so layout after the last image or font has painted.
  await page.evaluate(
    () =>
      new Promise((r) => {
        requestAnimationFrame(() => requestAnimationFrame(r))
        setTimeout(r, 1000)
      }),
  )
}

/** A page whose reads are held (`shot.hold`): wait for its loading state, with the app's frame drawn and, unless
 * who's signed in is held too, the page's own skeleton under it. */
async function held(page, hold) {
  await page.waitForSelector('.topbar')
  await page.waitForSelector(hold === 'all' ? '.page[aria-busy="true"] .skeleton' : '.app-main .skeleton, .app-main .spinner')
  // `page`: who's signed in is answered, so the account menu's avatar is in every shot. The skeleton can draw before
  // that answer (#568's frame comes first), and the shot raced it (queue build 3842 lost the avatar). With `all`, it's
  // held, so the avatar is never there.
  if (hold === 'page') {
    await page.waitForSelector('summary[aria-label="Account"] .avatar')
    await page.evaluate(() => Promise.all([...document.querySelectorAll('img.avatar')].map((i) => i.decode().catch(() => {}))))
  }
  await page.evaluate(() => document.fonts.ready)
  await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))))
}

/** Open the folded page titled `title` (its header's button), and leave nothing focused: the hint's tabbing starts
 * from the top of the page. */
async function unfold(page, title) {
  const button = page.locator('button.page-row-title', { hasText: new RegExp(`^${title}$`) })
  if ((await button.getAttribute('aria-expanded')) !== 'false') throw new Error(`"${title}" isn't a folded page`)
  await button.click()
  await page.evaluate(() => document.activeElement instanceof HTMLElement && document.activeElement.blur())
  await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))))
}

/** Tab to the control labelled `label`, which scrolls the page to it, and wait for its hint to open: a hint opens on
 * keyboard focus (not on a script's focus(), which isn't focus-visible) and closes when the page scrolls. */
async function openHint(page, label) {
  for (let i = 0; i < 200; i++) {
    await page.keyboard.press('Tab')
    if (await page.evaluate((l) => document.activeElement?.getAttribute('aria-label') === l, label)) {
      await page.getByRole('tooltip').waitFor()
      await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))))
      return
    }
  }
  throw new Error(`no control labelled "${label}" within 200 tabs`)
}

/** Tap the button so named the way a phone does (a touch press, then its click) and wait for its hint to open: what
 * someone on a phone sees when they tap a line below the fold, scrolled to first. */
async function tapHint(page, name) {
  const button = page.getByRole('button', { name, exact: true }).first()
  await button.scrollIntoViewIfNeeded()
  // The scroll's event arrives a frame later, and a hint closes on scroll: tap once it has, as a person would
  await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))))
  await button.dispatchEvent('pointerdown', { pointerType: 'touch', isPrimary: true, bubbles: true })
  await button.dispatchEvent('click')
  await page.getByRole('tooltip').waitFor()
  await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))))
}

/** Rest the mouse on the first element `selector` finds (an outline over a page's image), scrolled to first, and wait
 * for its tooltip to open. */
async function hoverHint(page, selector) {
  const target = page.locator(selector).first()
  await target.scrollIntoViewIfNeeded()
  // A tooltip closes on scroll, and the scroll's event arrives a frame later: hover once it has
  await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))))
  await target.hover()
  await page.getByRole('tooltip').waitFor()
  await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))))
}

/** Type into the fields so labelled, for a state that sends nothing (a repository address being edited). */
async function fillFields(page, fields) {
  for (const [label, value] of Object.entries(fields)) await page.getByLabel(label, { exact: true }).fill(value)
  // Tabbing to the hint then starts from the top of the page, not from the field
  await page.mouse.click(1, 1)
}

/** The Compare two PDFs page with files chosen (`shot.pdfs`: picker label → a SAMPLE_PDFS name) and compared, in the
 * browser. Two PDFs must give results and anything else the error: a site built without its wasm gives the error for
 * every pair, and that fails the shot rather than passing as the compared state. Nothing is sent; the page only
 * fetches its wasm. */
async function comparePdfs(page, files, clicks = []) {
  for (const [label, name] of Object.entries(files)) await page.locator('label.pdf-drop', { hasText: label }).locator('input[type=file]').setInputFiles({ name, mimeType: 'application/pdf', buffer: SAMPLE_PDFS[name].bytes() })
  await page.getByRole('button', { name: 'Compare', exact: true }).click()
  const results = Object.values(files).every((name) => SAMPLE_PDFS[name].pdf)
  const outcome = page.locator('.pdf-results, .pdf-compare [role=alert]').first()
  await outcome.waitFor({ timeout: 60_000 })
  if (results && !(await page.locator('.pdf-results').count())) {
    throw new Error(`comparing two PDFs gave an error: ${await outcome.innerText()}`)
  }
  if (!results && !(await page.locator('.pdf-compare [role=alert]').count())) throw new Error('a file that isn\'t a PDF compared')
  for (const n of clicks) await page.getByRole(n.role ?? 'button', { name: n.name ?? n, exact: true }).click() // a view of the results
  await settle(page)
}

/** Click the buttons so named, in order, for a state that sends nothing (a note's field open, a comment being placed),
 * and fail the shot if any of them does send something: it would change the seed under the other workers' pages. */
async function clickThrough(page, names, answered = []) {
  let sent = null
  await page.route('**/*', (route) => {
    // A write the shot answers itself (`shot.answer`) never reaches the seed
    if (route.request().method() === 'GET' || answered.includes(new URL(route.request().url()).pathname)) return route.fallback()
    sent ??= route.request().url()
    return route.abort()
  })
  // What the clicks start (an answered write, the reads after it) is drawn before the shot: main's build 6231 caught
  // empty-gitlab/new-token before its answered token showed
  let pending = 0
  const start = () => pending++
  const end = () => pending--
  page.on('request', start).on('requestfinished', end).on('requestfailed', end)
  // A button; a folded section's summary (`<details>`) by its text; a menu's summary (the account menu) by its
  // aria-label. Chrome gives a summary no button role
  for (const name of names) {
    const target = typeof name === 'object'
      ? page.getByRole(name.role, { name: name.name, exact: true }) // `{ role, name }`: another role's (a view's radio)
      : page.getByRole('button', { name, exact: true })
        .or(page.locator('summary', { hasText: new RegExp(`^${RegExp.escape(name)}$`) }))
        .or(page.locator(`summary[aria-label="${name}"]`))
    await target.first().click()
  }
  if (sent) throw new Error(`clicking ${names.map((n) => n.name ?? n).join(', ')} sent ${sent}`)
  for (const until = Date.now() + 15_000; pending > 0 && Date.now() < until; ) await new Promise((r) => setTimeout(r, 25))
  page.off('request', start).off('requestfinished', end).off('requestfailed', end)
  if (pending > 0) throw new Error(`clicking ${names.map((n) => n.name ?? n).join(', ')} left ${pending} request(s) unanswered after 15 s`)
  await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))))
}

/** Click the button so named (a page action, or Remove in a project's settings) and wait for its toast. Its request is
 * answered here, never sent, so the seed stays as it was for the shots after it and for the pages other workers are
 * taking at the same time; the toast stays open (`data-hold-toasts`) however long the shot takes. Any other write from
 * the page fails the shot: it would change the seed under them. */
async function takeAction(page, name) {
  let answered = 0
  let sent = null
  // A removal's list and id, so the list read again after it leaves that row out, as the real one would
  let gone = null
  await page.route('**/*', async (route) => {
    const request = route.request()
    if (request.method() === 'GET' && gone && new URL(request.url()).pathname.endsWith('/page-exceptions')) {
      const list = await (await route.fetch()).json()
      list[gone.list] = list[gone.list].filter((r) => r.id !== gone.id)
      return route.fulfill({ status: 200, contentType: 'application/json', body: JSON.stringify(list) })
    }
    // The context's own routes (the gallery's images) still answer the rest
    if (request.method() === 'GET') return route.fallback()
    const path = new URL(request.url()).pathname
    const action = request.method() === 'POST' && /\/pages\/\d+\/(variant|ignore)$/.test(path)
    const removal = request.method() === 'DELETE' && /\/page-exceptions\/(variant|ignore)\/\d+$/.test(path)
    if (!action && !removal) {
      sent ??= request.url()
      return route.abort()
    }
    answered++
    if (removal) {
      const [kind, id] = path.split('/').slice(-2)
      gone = { list: kind === 'variant' ? 'variants' : 'ignored', id: Number(id) }
    }
    const body = removal ? JSON.stringify({ removed: 0, undo: 'held' }) : '{}'
    return route.fulfill({ status: 200, contentType: 'application/json', body })
  })
  await page.evaluate(() => document.documentElement.setAttribute('data-hold-toasts', ''))
  await page.getByRole('button', { name, exact: true }).first().click()
  await page.locator('.toast').waitFor()
  if (sent) throw new Error(`"${name}" sent ${sent}, which capture.mjs doesn't answer`)
  if (!answered) throw new Error(`"${name}" showed its toast without the request capture.mjs answers`)
  await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))))
}

async function main() {
  const opts = args()
  const browser = await chromium.launch({
    ...(process.env.CHROME_PATH ? { executablePath: process.env.CHROME_PATH } : {}),
    args: STEADY_RASTER,
  })
  const contexts = new Map()
  const missing = new Set()
  const failures = []
  // The /screenshots/ page's gallery markup, drawn once from the stand-in screens (sample-gallery.mjs).
  let own = null
  // One context per variant, sign-in and scale, made once: workers asking for the same one at once share its promise.
  function context(variant, signedIn, scale = 1) {
    const key = `${variant}/${signedIn}/${scale}`
    if (!contexts.has(key)) contexts.set(key, newContext(variant, signedIn, scale))
    return contexts.get(key)
  }
  async function newContext(variant, signedIn, scale) {
    const [width, theme] = variant.split('-')
    const ctx = await browser.newContext({
      baseURL: opts.baseUrl,
      viewport: { width: Number(width), height: 900 },
      deviceScaleFactor: scale,
      colorScheme: theme,
      reducedMotion: 'reduce',
      locale: 'en-US',
      timezoneId: 'UTC',
    })
    // The site's figures come from VisualCI's own production gallery (GalleryImage), which changes when its
    // screenshots are approved: a screenshot of them would follow production. Never production here: each gallery
    // image is this run's own screenshot of the same page, taken first (the app's pages go before the rest), from
    // the seeded app, or a stand-in screen (isSample). One this run hasn't taken (a renamed page) fails the capture.
    await ctx.route(`${GALLERY}/**`, async (route) => {
      const name = decodeURIComponent(new URL(route.request().url()).pathname.slice(GALLERY_PATH.length + 1))
      // A gallery thumbnail (`<shot>.thumb.webp`, which the server makes from each published shot) is served this
      // run's screenshot it would be made from: the page scales it to the card either way.
      const shot = name.replace(/\.thumb\.webp$/, '.png')
      const dir = isSample(shot) ? samplesDir(opts.out) : opts.out
      const file = shot.startsWith('screenshots/') ? join(dir, shot.slice('screenshots/'.length)) : null
      const body = file ? await readFile(file).catch(() => null) : null
      if (!body) missing.add(name)
      await (body ? route.fulfill({ status: 200, contentType: 'image/png', body }) : route.fulfill({ status: 404, body: '' }))
    })
    // /screenshots/ lists the screens production's manifest had when the site was built: its gallery is drawn again
    // from fixed stand-in screens ([`ownGallery`]), so its shot doesn't change with every app screen.
    await ctx.route((url) => url.pathname === '/screenshots/', async (route) => {
      const page = await (await route.fetch()).text()
      const [start, end] = [page.indexOf(GALLERY_START), page.indexOf(GALLERY_END)]
      const why = own === null ? "the stand-in screens weren't drawn into it" : start < 0 || end < start ? 'its gallery markers are missing' : null
      if (why) {
        failures.push(`/screenshots/: ${why}`)
        return route.fulfill({ status: 500, body: why })
      }
      const body = page.slice(0, start + GALLERY_START.length) + own + page.slice(end)
      await route.fulfill({ status: 200, contentType: 'text/html; charset=utf-8', body })
    })
    await ctx.addInitScript((css) => {
      document.addEventListener('DOMContentLoaded', () => {
        const style = document.createElement('style')
        style.textContent = css
        document.head.appendChild(style)
      })
    }, NO_MOTION)
    // The clock reads NOW, without Playwright's fake timers: those also take over requestAnimationFrame and
    // setTimeout, which the app and the waits below need running.
    await ctx.addInitScript((now) => {
      const fixed = new Date(now).getTime()
      const RealDate = Date
      class FixedDate extends RealDate {
        constructor(...args) {
          super(...(args.length ? args : [fixed]))
        }
        static now() {
          return fixed
        }
      }
      globalThis.Date = FixedDate
    }, NOW)
    // Every page in the snapshot view it names, or its default: the view a ?mode= link opens is remembered in the
    // context's storage, which the pages other workers take at the same time share.
    await ctx.addInitScript(() => localStorage.removeItem('vci-view-mode'))
    await showHosts(ctx)
    if (signedIn) {
      const res = await ctx.request.post('/auth/dev-login', { data: { email: signInEmail(signedIn) } })
      if (!res.ok()) throw new Error(`dev-login: HTTP ${res.status()}`)
    }
    return ctx
  }

  let count = 0
  const steady = settler()
  const helps = new Map()
  let ownDrawn = null
  // Each screenshot at 1x (the baseline VisualCI compares). The app's, which the public gallery publishes, again at 2x
  // (`<variant>-2x`) for high-density screens: visualci.com's own pages use it in their srcset.
  const shots = (list) =>
    list
      .filter(([name]) => !opts.only || opts.only.split(',').some((part) => name.includes(part)))
      .flatMap(([name, target, signedIn, variants, shot = {}]) => {
        return variants.flatMap((v) => scalesOf(name).map((scale) => ({ name, target, signedIn, variant: v, scale, shot })))
      })
      // `--scale`: CI's two capture jobs, one taking every 1x shot (the app's, then the site's, whose figures are the
      // app's 1x shots) and one the app's 2x shots (sc-11988)
      .filter((job) => opts.scale === null || job.scale === Number(opts.scale))
  // The app's pages first, all of them: the site's figures show this run's screenshots of them (the gallery route
  // above). Within each group, CAPTURE_WORKERS pages at once, each in its own tab: 3 by default, which takes CI's
  // capture from about 320 s to 125 s with every screenshot byte for byte the same as one at a time (#567).
  const workers = Number(process.env.CAPTURE_WORKERS || 3)
  if (!Number.isInteger(workers) || workers < 1) throw new Error(`CAPTURE_WORKERS=${process.env.CAPTURE_WORKERS}: a whole number from 1`)
  const all = pages()
  for (const group of [all.filter(([n]) => n.startsWith('app/')), all.filter(([n]) => !n.startsWith('app/'))]) {
    const queue = shots(group)
    await Promise.all(
      Array.from({ length: workers }, async () => {
        for (let job = queue.shift(); job; job = queue.shift()) await take(job)
      }),
    )
  }
  // Each retry is a warning on the run and a line in its step summary, so a page that keeps needing one shows up
  async function retried(message) {
    const command = message.replace(/%/g, '%25').replace(/\r/g, '%0D').replace(/\n/g, '%0A')
    if (process.env.GITHUB_ACTIONS) console.log(`::warning title=Screenshot retried::${command}`)
    else console.warn(`${message}; trying it once more`)
    // Best effort: a summary that can't be written never stops the retry
    const summary = process.env.GITHUB_STEP_SUMMARY
    if (summary) await appendFile(summary, `- Screenshot retried: ${message.split('\n')[0]}\n`).catch(() => {})
  }
  // A shot that fails names itself, its path and the requests still loading (a page that never goes network-idle
  // fails settle's wait with only Playwright's timeout, which names none of them). A timeout while the page settles,
  // before the shot did anything to it, is tried once more in a fresh tab: main's capture timed out there twice on 9
  // Dec 2026, once on /changelog/, which loads only static files and listed none still loading (the tracker held URLs
  // then, not requests). A page that never settles fails both times.
  async function take(job) {
    for (let attempt = 1; ; attempt++) {
      const loading = new Set()
      const where = { path: null, page: null, settling: false }
      try {
        return await shoot(job, loading, where)
      } catch (e) {
        await where.page?.close().catch(() => {})
        const urls = [...new Set([...loading].map((r) => r.url()))]
        const still = urls.length ? `; still loading: ${urls.join(', ')}` : ''
        const at = where.path ? ` at ${where.path}` : ''
        const error = new Error(`${job.name} (${job.variant}${job.scale === 2 ? ' 2x' : ''})${at}: ${e.message}${still}`, { cause: e })
        if (attempt === 1 && where.settling && e.name === 'TimeoutError') {
          await retried(error.message)
          continue
        }
        throw error
      }
    }
  }
  async function shoot({ name, target, signedIn, variant, scale, shot }, loading, where) {
    const ctx = await context(variant, signedIn, scale)
    const page = await ctx.newPage()
    where.page = page
    // Each request, not its URL: a URL asked for twice stays loading until both are done
    page.on('request', (r) => loading.add(r))
    for (const done of ['requestfinished', 'requestfailed']) page.on(done, (r) => loading.delete(r))
    const api = async (path) => {
      const res = await ctx.request.get(path)
      if (!res.ok()) throw new Error(`${path}: HTTP ${res.status()}`)
      return res.json()
    }
    if (name === 'checks/screenshots-page') own = await (ownDrawn ??= ownGallery(opts.out))
    const path = typeof target === 'function' ? await target(api) : target
    where.path = path
    await routeReads(page, shot, path)
    // Session storage as the page finds it (`shot.storage`): what a page kept before leaving, such as the picker's count
    // before a refresh from GitHub, whose round trip through GitHub's sign-in a shot can't take
    // Hosts other than production's (`shot.hosts`), such as a self-hosted install's
    if (shot.hosts) await showHosts(page, shot.hosts)
    if (shot.storage) await page.addInitScript((items) => Object.entries(items).forEach(([k, v]) => sessionStorage.setItem(k, v)), shot.storage)
    // A text file (`shot.text`): drawn as Chrome shows a plain-text file (it would download a .md), in the variant's theme
    if (shot.text) {
      const res = await ctx.request.get(path)
      if (!res.ok()) throw new Error(`${name}: ${path} gave HTTP ${res.status()}`)
      const esc = (await res.text()).replace(/&/g, '&amp;').replace(/</g, '&lt;')
      await page.setContent(
        `<!DOCTYPE html><meta name="color-scheme" content="light dark"><pre style="white-space: pre-wrap; overflow-wrap: anywhere; margin: 8px; font: 13px monospace">${esc}</pre>`,
      )
    }
    const response = shot.text ? null : await page.goto(path, { waitUntil: 'load' })
    if (!shot.text && (!response || response.status() >= 400)) throw new Error(`${name}: ${path} gave HTTP ${response?.status()}`)
    if (name === 'changelog') await changelogUntil(page, CHANGELOG_UNTIL)
    if (shot.hold) await held(page, shot.hold)
    else {
      where.settling = true
      await settle(page, shot)
      where.settling = false
    }
    if (shot.hold) await paint(page)
    else if (shot.hint) {
      if (shot.fill) await fillFields(page, shot.fill)
      if (shot.unfold) await unfold(page, shot.unfold)
      await openHint(page, shot.hint)
    }
    else if (shot.tap) await tapHint(page, shot.tap)
    else if (shot.hover) await hoverHint(page, shot.hover)
    else if (shot.action) await takeAction(page, shot.action)
    else if (shot.pdfs) {
      await comparePdfs(page, shot.pdfs, shot.clicks)
      await unstick(page)
      await paint(page)
    }
    else if (shot.clicks) {
      if (shot.fill) await fillFields(page, shot.fill)
      await clickThrough(page, shot.clicks, Object.keys(shot.answer ?? {}).map((key) => answerKey(key)[1]))
    }
    else {
      // Fields filled with nothing else to do: what the page shows for that input (a token field the address asks for)
      if (shot.fill) await fillFields(page, shot.fill)
      await unstick(page)
      await paint(page)
    }
    // What the steps above rendered (a click's thumbnails), read, loaded and painted; a held page's reads wait on purpose
    if (!shot.hold) {
      await page.waitForFunction((sel) => !document.querySelector(sel), busy(shot), { timeout: 15_000 })
      await loadImages(page)
      await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))))
    }
    await refuseCrashed(page, `${name}/${variant}`)
    const file = join(opts.out, `${name}/${variant}${scale === 2 ? '-2x' : ''}.png`)
    await mkdir(dirname(file), { recursive: true })
    const fullPage = !shot.hint && !shot.tap && !shot.hover && !shot.action && !shot.clicks
    if (fullPage) await frameViewport(page)
    await writeFile(file, await steady.capture(() => page.screenshot({ fullPage, animations: 'disabled', caret: 'hide' }), `${name}/${variant}`))
    if (opts.text && scale === 1) await saveShotText(page, join(opts.text, `${name}/${variant}.txt`))
    // A page shot with a hint open, or its reads held, has its Help popovers shot from another page
    const plain = !shot.hold && !shot.hint && !shot.tap && !shot.hover
    if (scale === 1 && variant === '1440-light' && plain) await shootHelps(page, name, helps)
    await page.close()
    count++
  }
  await browser.close()
  if (!failures.length) count += await writeHelps(helps, opts.out, opts.text)
  // Only a full run takes every page the site's figures show
  if (failures.length) throw new Error(failures.join('; '))
  if (missing.size && !opts.only) throw new Error(`the site shows gallery images this run didn't take: ${[...missing].join(', ')}`)
  console.log(`${count} screenshots in ${opts.out}`)
  console.log(steady.report())
}

main().catch((e) => {
  console.error(e)
  process.exit(1)
})
