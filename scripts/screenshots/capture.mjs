// VisualCI's own screenshots: the landing page, the docs and the app, against a server seeded with
// `visualci-server task screenshots:seed` (server/src/tasks/screenshots_seed.rs). Each page is taken at 1440 and 390 px
// wide, light and dark, as `<page>/<width>-<theme>.png` under the output folder, for `visualci upload`.
//
//   node capture.mjs [--base-url http://127.0.0.1:5151] [--out out/shots] [--only <substring>]
//
// Pages must come out the same on every run of unchanged code (`node stable.mjs` checks): the browser's clock is frozen
// at the seed's NOW, animations and transitions are off, and each shot waits for the network, fonts and images.
import { mkdir } from 'node:fs/promises'
import { dirname, join } from 'node:path'
import { chromium } from 'playwright'

// Matches NOW and EMAIL in server/src/tasks/screenshots_seed.rs.
const NOW = '2026-11-20T15:00:00Z'
const EMAIL = 'ada@example.com'

const DOCS = [
  'index', 'quick-start', 'agents', 'pdfs', 'screenshots', 'support',
  'ci/github-actions', 'ci/circleci', 'ci/buildkite', 'ci/gitlab', 'ci/other',
  'snapshots/jest', 'snapshots/vitest', 'snapshots/insta', 'snapshots/syrupy', 'snapshots/rspec-snapshot',
  'reference/cli', 'reference/api', 'reference/credits',
]

// Every page at both widths and both themes, except the docs: they share one layout, so each docs page is taken at
// 1440 light and 390 dark, which still covers both widths and both themes.
const ALL = ['1440-light', '1440-dark', '390-light', '390-dark']
const DOCS_VARIANTS = ['1440-light', '390-dark']

/** The pages: [name, path or async (api) => path, signed in?, variants]. */
function pages() {
  const snapshot = (project, number, name) => async (api) => {
    const data = await api(`/api/ui/orgs/acme/projects/${project}/builds/${number}`)
    const row = data.snapshots.find((s) => s.name === name)
    if (!row) throw new Error(`no snapshot ${name} in ${project} build ${number}`)
    return `/acme/${project}/builds/${number}/snapshots/${row.id}`
  }
  return [
    ['landing', '/', false, ALL],
    ...DOCS.map((slug) => [`docs/${slug}`, slug === 'index' ? '/docs/' : `/docs/${slug}/`, false, DOCS_VARIANTS]),
    ['app/orgs', '/', true, ALL],
    ['app/org', '/acme', true, ALL],
    ['app/project/builds', '/acme/web', true, ALL],
    ['app/project/settings', '/acme/web?tab=settings', true, ALL],
    ['app/project/tokens', '/acme/web?tab=tokens', true, ALL],
    ['app/build/changes', '/acme/web/builds/3', true, ALL],
    ['app/build/approved', '/acme/web/builds/4', true, ALL],
    ['app/build/failed', '/acme/invoices/builds/2', true, ALL],
    ['app/snapshot/image', snapshot('web', 3, 'dashboard/1440-light'), true, ALL],
    ['app/snapshot/pdf', snapshot('web', 3, 'receipt.pdf'), true, ALL],
    ['app/snapshot/json', snapshot('web', 3, 'api/orders.json'), true, ALL],
    ['app/snapshot/html', snapshot('web', 3, 'emails/welcome.html'), true, ALL],
    ['app/snapshot/text', snapshot('web', 3, 'cli/help.txt'), true, ALL],
    ['app/billing/team', '/acme/billing', true, ALL],
    ['app/billing/free', '/side-project/billing', true, ALL],
    ['app/account', '/account', true, ALL],
  ]
}

const NO_MOTION = `*, *::before, *::after {
  animation: none !important; transition: none !important; caret-color: transparent !important;
  scroll-behavior: auto !important;
}`

function args() {
  const out = { baseUrl: 'http://127.0.0.1:5151', out: 'out/shots', only: null }
  const argv = process.argv.slice(2)
  for (let i = 0; i < argv.length; i++) {
    const key = argv[i].replace(/^--/, '').replace(/-(\w)/g, (_, c) => c.toUpperCase())
    if (!(key in out)) throw new Error(`unknown option ${argv[i]}`)
    out[key] = argv[++i]
  }
  return out
}

async function settle(page) {
  await page.waitForLoadState('networkidle')
  // Lazy images below the fold (or hidden by the other theme) never load on their own: load them all now, so a full-page
  // shot doesn't catch them half-loaded.
  const pending = await page.evaluate(async () => {
    await document.fonts.ready
    const waits = [...document.images].map((img) => {
      img.loading = 'eager'
      if (img.complete) return null
      return new Promise((resolve) => {
        img.addEventListener('load', resolve, { once: true })
        img.addEventListener('error', resolve, { once: true })
      })
    })
    const timeout = new Promise((resolve) => setTimeout(() => resolve('timeout'), 10_000))
    const result = await Promise.race([Promise.all(waits), timeout])
    return result === 'timeout' ? [...document.images].filter((i) => !i.complete).map((i) => i.src) : []
  })
  if (pending.length) throw new Error(`images still loading after 10s: ${pending.join(', ')}`)
  await page.waitForLoadState('networkidle')
  // Loading states that outlast network idle (a query retrying) would make a flaky shot: wait them out.
  await page.waitForFunction(() => !document.querySelector('.spinner, .skeleton, [aria-busy="true"]'), null, { timeout: 15_000 })
  // Two frames, so layout after the last image or font has painted.
  await page.evaluate(
    () =>
      new Promise((r) => {
        requestAnimationFrame(() => requestAnimationFrame(r))
        setTimeout(r, 1000)
      }),
  )
}

/** A full-page shot stitches the page as if the viewport were the whole page tall, so a sticky bar (the settings page's
 * Save bar, the review bar) is drawn wherever the first viewport ended, over the content there. Sticky elements become
 * static (they stay in the flow, at their own place in the page) and fixed ones absolute, so nothing covers anything. */
async function unstick(page) {
  await page.evaluate(() => {
    for (const el of document.querySelectorAll('body *')) {
      const pos = getComputedStyle(el).position
      if (pos === 'sticky') el.style.setProperty('position', 'static', 'important')
      else if (pos === 'fixed') el.style.setProperty('position', 'absolute', 'important')
    }
  })
  await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))))
}

async function main() {
  const opts = args()
  // Software rasterising on one thread, one colour profile and greyscale text: with the GPU and partial raster, small SVG
  // icons came out a few pixels different from run to run.
  const browser = await chromium.launch({
    ...(process.env.CHROME_PATH ? { executablePath: process.env.CHROME_PATH } : {}),
    args: [
      '--disable-gpu',
      '--force-color-profile=srgb',
      '--disable-partial-raster',
      '--disable-skia-runtime-opts',
      '--disable-lcd-text',
      '--font-render-hinting=none',
      '--num-raster-threads=1',
    ],
  })
  const contexts = new Map()
  async function context(variant, signedIn) {
    const key = `${variant}/${signedIn}`
    if (contexts.has(key)) return contexts.get(key)
    const [width, theme] = variant.split('-')
    const ctx = await browser.newContext({
      baseURL: opts.baseUrl,
      viewport: { width: Number(width), height: 900 },
      deviceScaleFactor: 1,
      colorScheme: theme,
      reducedMotion: 'reduce',
      locale: 'en-US',
      timezoneId: 'UTC',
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
    if (signedIn) {
      const res = await ctx.request.post('/auth/dev-login', { data: { email: EMAIL } })
      if (!res.ok()) throw new Error(`dev-login: HTTP ${res.status()}`)
    }
    contexts.set(key, ctx)
    return ctx
  }

  let count = 0
  for (const [name, target, signedIn, variants] of pages()) {
    if (opts.only && !name.includes(opts.only)) continue
    for (const variant of variants) {
      const ctx = await context(variant, signedIn)
      const page = await ctx.newPage()
      const api = async (path) => {
        const res = await ctx.request.get(path)
        if (!res.ok()) throw new Error(`${path}: HTTP ${res.status()}`)
        return res.json()
      }
      const path = typeof target === 'function' ? await target(api) : target
      const response = await page.goto(path, { waitUntil: 'load' })
      if (!response || response.status() >= 400) throw new Error(`${name}: ${path} gave HTTP ${response?.status()}`)
      await settle(page)
      await unstick(page)
      const file = join(opts.out, `${name}/${variant}.png`)
      await mkdir(dirname(file), { recursive: true })
      await page.screenshot({ path: file, fullPage: true, animations: 'disabled', caret: 'hide' })
      await page.close()
      count++
    }
  }
  await browser.close()
  console.log(`${count} screenshots in ${opts.out}`)
}

main().catch((e) => {
  console.error(e)
  process.exit(1)
})
