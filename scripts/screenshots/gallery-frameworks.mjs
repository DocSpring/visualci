// The gallery's framework integrations in a real browser (clients/gallery: react's Next.js example, docusaurus,
// vitepress, and the Python package's MkDocs example): each example site is built offline (the contract's fleetlayer
// fixture as its manifest), served, and checked in Chromium. The page hydrates with no console error (a React or Vue
// hydration mismatch logs one), the gallery's switches and full-size view work, a client-side navigation to another
// page hydrates its gallery, and a gallery with the theme switch off follows the site's own light and dark toggle.
// Then the tour page's shots, at 1440 and 390 px wide, light and dark, as `gallery-frameworks/<site>/<width>-<theme>.png`.
//
//   node gallery-frameworks.mjs [--out out/shots] [--only next,docusaurus,vitepress,mkdocs]
//
// Needs `pnpm install && pnpm build` in clients/gallery, `bin/assets` in clients/gallery/python, and a Python with
// the package, MkDocs and Material installed (pip install -r examples/requirements.txt -e .): GALLERY_PYTHON, default
// python3.
import { execFileSync, spawn } from 'node:child_process'
import { mkdir, readFile, rm, stat } from 'node:fs/promises'
import { createServer } from 'node:http'
import { dirname, extname, join, normalize } from 'node:path'
import { fileURLToPath } from 'node:url'
import { chromium } from 'playwright'

import { routePictures } from './gallery-pictures.mjs'
import { STEADY_RASTER } from './raster.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const gallery = join(here, '../../clients/gallery')
const fixture = join(gallery, 'contract/fixtures/fleetlayer/manifest.json')
const stub = join(gallery, 'js/test/stub-fetch.mjs')

function args() {
  const out = { out: 'out/shots', only: 'next,docusaurus,vitepress,mkdocs' }
  const argv = process.argv.slice(2)
  for (let i = 0; i < argv.length; i++) {
    const key = argv[i].replace(/^--/, '')
    if (!(key in out)) throw new Error(`unknown option ${argv[i]}`)
    out[key] = argv[++i]
  }
  return out
}

const stubEnv = {
  ...process.env,
  NEXT_TELEMETRY_DISABLED: '1',
  DOCUSAURUS_TELEMETRY_DISABLED: '1',
  NODE_OPTIONS: `${process.env.NODE_OPTIONS ?? ''} --import ${stub}`.trim(),
  GALLERY_STUB_MANIFEST: fixture,
}
const run = (cmd, argv, cwd, env = stubEnv) => execFileSync(cmd, argv, { cwd, env, stdio: ['ignore', 'ignore', 'inherit'] })

// MkDocs, with the manifest URL in each page answered from the fixture.
const MKDOCS_BUILD = `
import json, sys
from visualci_gallery import mkdocs_plugin
manifest = json.load(open(sys.argv[1]))
mkdocs_plugin.fetch = lambda url, **kw: manifest
from mkdocs.commands.build import build
from mkdocs.config import load_config
build(load_config("mkdocs.yml", site_dir="site"))
`

/** Each site: how it's built, what serves it, its pages, and the selectors for its own links and dark toggle. */
const SITES = {
  next: {
    dir: join(gallery, 'react/examples/next'),
    build: (dir) => run(join(dir, 'node_modules/.bin/next'), ['build'], dir),
    start: (dir, port) => spawn(join(dir, 'node_modules/.bin/next'), ['start', '-p', String(port)], { cwd: dir, stdio: 'ignore' }),
    pages: { gallery: '/screenshots', tour: '/tour', app: '/app' },
    toggle: '#theme-toggle',
  },
  docusaurus: {
    dir: join(gallery, 'docusaurus/examples/site'),
    build: (dir) => run(join(dir, 'node_modules/.bin/docusaurus'), ['build'], dir),
    root: 'build',
    pages: { gallery: '/docs/screenshots', tour: '/docs/tour', app: '/docs/app' },
    // Docusaurus 3.10 cycles system, light, dark.
    toggle: 'button[aria-label*="dark and light mode"]',
  },
  vitepress: {
    dir: join(gallery, 'vitepress/examples/site'),
    build: (dir) => run(join(dir, 'node_modules/.bin/vitepress'), ['build'], dir),
    root: '.vitepress/dist',
    pages: { gallery: '/screenshots', tour: '/tour', app: '/app' },
    toggle: '.VPNavBar button.VPSwitchAppearance',
  },
  mkdocs: {
    dir: join(gallery, 'python/examples/mkdocs'),
    // Material's instant navigation treats only the sitemap's URLs, made from site_url, as the site's own pages.
    build: (dir, base) => run(process.env.GALLERY_PYTHON || 'python3', ['-c', MKDOCS_BUILD, fixture], dir, { ...process.env, SITE_URL: `${base}/` }),
    root: 'site',
    pages: { gallery: '/screenshots/', tour: '/tour/', app: '/app/' },
    toggle: 'form[data-md-component="palette"] label:not([hidden])',
  },
}

const TYPES = { '.html': 'text/html', '.js': 'text/javascript', '.css': 'text/css', '.json': 'application/json', '.svg': 'image/svg+xml', '.woff2': 'font/woff2' }

/** A static server for a built site: /a/ is a/index.html, /a is a.html or a/index.html. */
function serveStatic(root, port) {
  const server = createServer(async (req, res) => {
    const path = normalize(decodeURIComponent(new URL(req.url, 'http://x').pathname)).replace(/^(\.\.[/\\])+/, '')
    for (const candidate of [path, `${path}.html`, join(path, 'index.html')]) {
      const file = join(root, candidate)
      if ((await stat(file).catch(() => null))?.isFile()) {
        res.writeHead(200, { 'content-type': TYPES[extname(file)] ?? 'application/octet-stream' })
        res.end(await readFile(file))
        return
      }
    }
    res.writeHead(404).end('not found')
  })
  return new Promise((resolve) => server.listen(port, '127.0.0.1', () => resolve({ kill: () => server.close() })))
}

async function waitFor(url) {
  for (let i = 0; i < 120; i++) {
    if (await fetch(url).then((r) => r.ok, () => false)) return
    await new Promise((r) => setTimeout(r, 500))
  }
  throw new Error(`${url} didn't come up`)
}

const PAGE_CSS = '*, *::before, *::after { animation: none !important; transition: none !important; caret-color: transparent !important; }'

/** The gallery on the page has been hydrated (hydrate() sets the section's theme), once the page's scripts have all
 * loaded and run: a framework that re-renders part of the page after its first pass must not leave the check holding
 * a copy of the gallery that's gone. */
async function hydrated(page) {
  await page.waitForLoadState('networkidle')
  await page.waitForSelector('section.vg[data-vg-theme]', { timeout: 15000 })
}

async function check(browser, name, base, sizes) {
  const site = SITES[name]
  const ctx = await browser.newContext({ viewport: { width: 1440, height: 900 }, colorScheme: 'light', reducedMotion: 'reduce' })
  await routePictures(ctx, sizes)
  const page = await ctx.newPage()
  const errors = []
  page.on('console', (m) => m.type() === 'error' && errors.push(m.text()))
  page.on('pageerror', (e) => errors.push(String(e)))
  const fail = (what) => {
    throw new Error(`${name}: ${what}${errors.length ? `\nconsole errors:\n${errors.join('\n')}` : ''}\npage: ${page.url()}`)
  }

  await page.goto(base + site.pages.gallery)
  await hydrated(page)
  const theme = () => page.getAttribute('section.vg', 'data-vg-theme')
  await page.click('.vg-panel:not([hidden]) [data-vg-dim="theme"] [data-vg-set="dark"]')
  if ((await theme()) !== 'dark') fail('the Dark button did nothing')
  await page.click('.vg-panel:not([hidden]) [data-vg-dim="theme"] [data-vg-set="light"]')
  await page.click('.vg-panel:not([hidden]) .vg-card a.vg-thumb')
  await page.waitForSelector('dialog.vg-box[open]', { timeout: 5000 }).catch(() => fail("a card didn't open the full-size view"))
  await page.keyboard.press('Escape')
  await page.waitForSelector('dialog.vg-box:not([open])', { state: 'attached' })

  // A client-side navigation: the page isn't reloaded (the marker stays), and the new page's gallery is hydrated.
  await page.evaluate(() => (window.__vgMarker = true))
  await page.click(`a[href$="${site.pages.tour}"], a[href$="${site.pages.tour.replace(/\/$/, '')}"], a[href$="${site.pages.tour.replace(/\/$/, '')}.html"]`)
  await page.waitForFunction(() => document.querySelector('section.vg')?.getAttribute('aria-label') === 'See it in action', null, { timeout: 15000 })
  await hydrated(page)
  if (!(await page.evaluate(() => window.__vgMarker))) fail('the link to the tour reloaded the page instead of navigating in it')
  await page.click('.vg-panel:not([hidden]) [data-vg-dim="theme"] [data-vg-set="dark"]')
  if ((await theme()) !== 'dark') fail("the tour's gallery wasn't hydrated after a client-side navigation")
  // The site's own article styles mustn't break the grid: at 1440 px the first two cards sit side by side.
  const tops = await page.$$eval('.vg-panel:not([hidden]) .vg-card', (cards) => cards.slice(0, 2).map((c) => Math.round(c.getBoundingClientRect().top)))
  if (tops.length < 2 || tops[0] !== tops[1]) fail(`the grid's first two cards aren't side by side (tops ${tops.join(', ')}): the site's CSS outranks gallery.css`)

  // The theme switch off: the gallery follows the site's own toggle.
  await page.goto(base + site.pages.app)
  await hydrated(page)
  if ((await page.getAttribute('section.vg', 'data-vg-theme-source')) !== 'page') fail('the app page should follow the page')
  // A toggle may step through a "system" setting first: click it until the site's theme changes, up to three times.
  const before = await theme()
  let changed = false
  for (let i = 0; i < 3 && !changed; i++) {
    await page.click(site.toggle)
    changed = await page
      .waitForFunction((b) => document.querySelector('section.vg').getAttribute('data-vg-theme') !== b, before, { timeout: 2000 })
      .then(() => true, () => false)
  }
  if (!changed) fail(`the gallery stayed ${before} when the site's toggle switched theme`)
  if (errors.length) fail('console errors on the pages')
  await ctx.close()
}

async function shoot(browser, name, base, sizes, out) {
  for (const width of [1440, 390]) {
    for (const theme of ['light', 'dark']) {
      const ctx = await browser.newContext({ viewport: { width, height: 900 }, colorScheme: theme, reducedMotion: 'reduce' })
      await routePictures(ctx, sizes)
      const page = await ctx.newPage()
      await page.goto(base + SITES[name].pages.tour)
      await page.addStyleTag({ content: PAGE_CSS })
      await hydrated(page)
      // The site follows the reader's setting; the gallery, with its own switch, is set to match.
      await page.evaluate((t) => {
        const button = document.querySelector(`.vg-panel:not([hidden]) [data-vg-dim="theme"] [data-vg-set="${t}"]`)
        if (button) button.click()
      }, theme)
      await page.evaluate(async () => {
        for (const img of document.images) img.loading = 'eager'
        await Promise.all([...document.images].map((i) => (i.complete ? null : new Promise((r) => (i.onload = i.onerror = r)))))
        await document.fonts.ready
        await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))
      })
      const path = join(out, 'gallery-frameworks', name, `${width}-${theme}.png`)
      await mkdir(dirname(path), { recursive: true })
      await page.screenshot({ path, fullPage: true, animations: 'disabled' })
      await ctx.close()
    }
  }
}

async function main() {
  const opts = args()
  const manifest = JSON.parse(await readFile(fixture, 'utf8'))
  const sizes = new Map(manifest.groups.flatMap((g) => g.items.map((i) => [i.url, [i.width, i.height]])))
  const browser = await chromium.launch({ args: STEADY_RASTER })
  let port = 5190
  try {
    for (const name of opts.only.split(',')) {
      const site = SITES[name]
      if (!site) throw new Error(`unknown site ${name}`)
      if (site.root) await rm(join(site.dir, site.root), { recursive: true, force: true })
      const base = `http://127.0.0.1:${++port}`
      site.build(site.dir, base)
      const server = site.start ? site.start(site.dir, port) : await serveStatic(join(site.dir, site.root), port)
      try {
        await waitFor(base + site.pages.gallery)
        await check(browser, name, base, sizes)
        await shoot(browser, name, base, sizes, opts.out)
      } finally {
        server.kill()
      }
      console.log(`gallery-frameworks: ${name} checked, 4 screenshots`)
    }
  } finally {
    await browser.close()
  }
}

await main()
