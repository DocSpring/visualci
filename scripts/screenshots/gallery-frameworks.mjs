// The gallery's framework integrations in a real browser (clients/gallery: react's Next.js example, docusaurus,
// vitepress, the Python package's MkDocs example and the Hugo module's example): each example site is built offline
// (the contract's fleetlayer fixture as its manifest), served, and checked in Chromium. The page hydrates with no console
// error (a React or Vue hydration mismatch logs one), the gallery's switches and full-size view work, a client-side
// navigation to another page hydrates its gallery (a plain link's page load, on Hugo's static site), and a gallery with
// the theme switch off follows the site's own light and dark toggle. The overview page shows one screenshot, a linked
// <picture> with its dark shot.
// Then the tour page's shots, at 1440 and 390 px wide, light and dark, as `gallery-frameworks/<site>/<width>-<theme>.png`.
//
//   node gallery-frameworks.mjs [--out out/shots] [--only next,docusaurus,vitepress,mkdocs,hugo]
//
// Needs `pnpm install && pnpm build` in clients/gallery, `bin/assets` in clients/gallery/python, a Python with the
// package, MkDocs and Material installed (pip install -r examples/requirements.txt -e .): GALLERY_PYTHON, default
// python3, and Hugo (mise.toml).
import { execFileSync, spawn } from 'node:child_process'
import { cp, mkdir, mkdtemp, readdir, readFile, rm, stat, writeFile } from 'node:fs/promises'
import { createServer } from 'node:http'
import { tmpdir } from 'node:os'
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
  const out = { out: 'out/shots', only: 'next,docusaurus,vitepress,mkdocs,hugo' }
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

// Hugo reads the manifest itself, with no hook to answer it from the fixture: a copy of the example site reads it from
// a local server instead (Hugo's security policy allows that address in the copy), with the workspace's built script and
// stylesheet as the site's own copies (assets/visualci-gallery/) in place of jsDelivr's, and the module from this
// checkout (HUGO_MODULE_REPLACEMENTS).
async function buildHugo(dir) {
  const work = await mkdtemp(join(tmpdir(), 'gallery-hugo-'))
  const manifest = await readFile(fixture)
  const server = createServer((req, res) => res.writeHead(200, { 'content-type': 'application/json' }).end(manifest))
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve))
  const url = `http://127.0.0.1:${server.address().port}/g/acme/web/gallery.json`
  try {
    await cp(dir, work, { recursive: true, filter: (src) => !/[/\\](public|resources)$/.test(src) })
    for (const folder of ['content', 'layouts', 'data']) {
      for (const name of await readdir(join(work, folder), { recursive: true })) {
        const file = join(work, folder, name)
        if (!(await stat(file)).isFile()) continue
        await writeFile(file, (await readFile(file, 'utf8')).replaceAll('https://app.visualci.com/g/acme/web/gallery.json', url))
      }
    }
    await mkdir(join(work, 'assets/visualci-gallery'), { recursive: true })
    for (const name of ['gallery.css', 'gallery.iife.js']) await cp(join(gallery, 'js/dist', name), join(work, 'assets/visualci-gallery', name))
    await writeFile(join(work, 'offline.toml'), "[security.http]\n  urls = ['^http://127\\.0\\.0\\.1:']\n")
    const env = { ...process.env, HUGO_MODULE_REPLACEMENTS: `github.com/DocSpring/visualci/clients/gallery/hugo -> ${join(gallery, 'hugo')}` }
    const argv = ['--config', 'hugo.toml,offline.toml', '--logLevel', 'error', '--cacheDir', join(work, 'cache'), '--destination', join(dir, 'public')]
    await new Promise((resolve, reject) => {
      const hugo = spawn('hugo', argv, { cwd: work, env, stdio: ['ignore', 'ignore', 'inherit'] })
      hugo.on('error', reject)
      hugo.on('exit', (code) => (code === 0 ? resolve() : reject(new Error(`hugo exited with ${code}`))))
    })
  } finally {
    server.close()
    await rm(work, { recursive: true, force: true })
  }
}

/** Each site: how it's built, what serves it, its pages, and the selectors for its own links and dark toggle. */
const SITES = {
  next: {
    dir: join(gallery, 'react/examples/next'),
    build: (dir) => run(join(dir, 'node_modules/.bin/next'), ['build'], dir),
    start: (dir, port) => spawn(join(dir, 'node_modules/.bin/next'), ['start', '-p', String(port)], { cwd: dir, stdio: 'ignore' }),
    pages: { gallery: '/screenshots', tour: '/tour', app: '/app', screenshot: '/overview', tabs: '/shots' },
    toggle: '#theme-toggle',
  },
  docusaurus: {
    dir: join(gallery, 'docusaurus/examples/site'),
    build: (dir) => run(join(dir, 'node_modules/.bin/docusaurus'), ['build'], dir),
    root: 'build',
    pages: { gallery: '/docs/screenshots', tour: '/docs/tour', app: '/docs/app', screenshot: '/docs/overview', tabs: '/shots' },
    // Docusaurus 3.10 cycles system, light, dark.
    toggle: 'button[aria-label*="dark and light mode"]',
  },
  vitepress: {
    dir: join(gallery, 'vitepress/examples/site'),
    build: (dir) => run(join(dir, 'node_modules/.bin/vitepress'), ['build'], dir),
    root: '.vitepress/dist',
    pages: { gallery: '/screenshots', tour: '/tour', app: '/app', screenshot: '/overview', tabs: '/shots' },
    toggle: '.VPNavBar button.VPSwitchAppearance',
  },
  mkdocs: {
    dir: join(gallery, 'python/examples/mkdocs'),
    // Material's instant navigation treats only the sitemap's URLs, made from site_url, as the site's own pages.
    build: (dir, base) => run(process.env.GALLERY_PYTHON || 'python3', ['-c', MKDOCS_BUILD, fixture], dir, { ...process.env, SITE_URL: `${base}/` }),
    root: 'site',
    pages: { gallery: '/screenshots/', tour: '/tour/', app: '/app/', screenshot: '/overview/' },
    toggle: 'form[data-md-component="palette"] label:not([hidden])',
  },
  hugo: {
    dir: join(gallery, 'hugo/examples/site'),
    build: buildHugo,
    root: 'public',
    pages: { gallery: '/screenshots/', tour: '/tour/', app: '/app/', screenshot: '/overview/', tabs: '/shots' },
    toggle: '#theme-toggle',
    // A static site: a link loads the next page, whose gallery hydrates on load.
    reloads: true,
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

  if (site.pages.tabs) await checkTabPages(page, base + site.pages.tabs, fail)

  // A client-side navigation: the page isn't reloaded (the marker stays), and the new page's gallery is hydrated.
  await page.evaluate(() => (window.__vgMarker = true))
  await page.click(`a[href$="${site.pages.tour}"], a[href$="${site.pages.tour.replace(/\/$/, '')}"], a[href$="${site.pages.tour.replace(/\/$/, '')}.html"]`)
  await page.waitForFunction(() => document.querySelector('section.vg')?.getAttribute('aria-label') === 'See it in action', null, { timeout: 15000 })
  await hydrated(page)
  if (!site.reloads && !(await page.evaluate(() => window.__vgMarker))) fail('the link to the tour reloaded the page instead of navigating in it')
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

  // One screenshot (the Screenshot component, or MkDocs's and Hugo's block): a <picture> with the dark shot, linked to
  // the full-size original, its image loaded.
  await page.goto(base + site.pages.screenshot)
  await page.waitForLoadState('networkidle')
  const shot = await page.$$eval('a > picture', (pictures) =>
    pictures.map((p) => {
      const img = p.querySelector('img')
      img.loading = 'eager'
      return { source: !!p.querySelector('source[media="(prefers-color-scheme: dark)"]'), href: p.parentElement.getAttribute('href'), src: img.getAttribute('src') }
    }),
  )
  if (shot.length !== 1 || !shot[0].source || shot[0].href !== shot[0].src) fail(`the overview page should show one linked <picture> with a dark source, not ${JSON.stringify(shot)}`)
  await page.waitForFunction(() => document.querySelector('a > picture img')?.naturalWidth > 0, null, { timeout: 15000 }).catch(() => fail("the overview page's screenshot didn't load"))
  if (errors.length) fail('console errors on the pages')
  await ctx.close()
}

/** Path mode (the site's page per group under `at`): a tab is a link that switches in place, with no page load, to the
 * tab's own URL and title; Back goes to the tab before; and the tab's URL, loaded on its own, shows that tab. */
async function checkTabPages(page, at, fail) {
  const shown = () => page.evaluate(() => document.querySelector('section.vg [role="tab"][aria-selected="true"]')?.getAttribute('href'))
  const path = () => page.evaluate(() => location.pathname.replace(/\/$/, ''))
  await page.goto(`${at}/iphone`)
  await hydrated(page)
  if ((await shown()) !== '/shots/iphone') fail(`${at}/iphone shows the tab ${await shown()}`)
  if ((await page.title()) !== 'Acme for iPhone: screenshots') fail(`${at}/iphone's title is ${await page.title()}`)
  await page.evaluate(() => (window.__vgTabs = true))
  const entries = () => page.evaluate(() => history.length)
  const before = await entries()
  await page.click('section.vg a[role="tab"][href="/shots/web"]')
  await page.waitForFunction(() => location.pathname.replace(/\/$/, '') === '/shots/web', null, { timeout: 5000 }).catch(() => fail('a click on the Web tab left the URL at ' + page.url()))
  if (!(await page.evaluate(() => window.__vgTabs))) fail('a click on a tab loaded its page instead of switching in place')
  if ((await shown()) !== '/shots/web' || (await page.title()) !== 'Acme on the web: screenshots') fail(`after a click on Web: tab ${await shown()}, title ${await page.title()}`)
  // One click, one history entry: a framework's router that also navigates (VitePress's, to /shots/web.html) adds a
  // second, and Back then stops on the tab it left. Checked after the page has settled, so a late push counts.
  await page.waitForLoadState('networkidle')
  if ((await entries()) !== before + 1) fail(`a click on the Web tab added ${(await entries()) - before} history entries, at ${await path()}`)
  await page.goBack()
  await page.waitForFunction(() => document.querySelector('section.vg [role="tab"][aria-selected="true"]')?.getAttribute('href') === '/shots/iphone', null, { timeout: 5000 }).catch(async () => fail(`Back left the tab ${await shown()} at ${await path()}`))
  await page.goto(`${at}/web`)
  await hydrated(page)
  if ((await shown()) !== '/shots/web') fail(`${at}/web, loaded on its own, shows the tab ${await shown()}`)
  await page.goto(at)
  await hydrated(page)
  const canonical = await page.getAttribute('link[rel="canonical"]', 'href')
  if ((await shown()) !== '/shots/web' || !canonical?.endsWith('/shots/web')) fail(`${at} shows ${await shown()} with the canonical URL ${canonical}`)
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
      await site.build(site.dir, base)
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
