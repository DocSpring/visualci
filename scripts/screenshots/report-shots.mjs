// `visualci report`'s page (Local VisualCI, sc-12046), opened from the file the CLI writes, as people open it from a
// CI artifact: the build list with the read-only banner, a changed image (side by side, diff, slider), a PDF's page,
// and a run with no changes. Taken at 1440 and 390 px wide, light and dark, as `local-report/<page>/<width>-<theme>.png`
// under --out, beside capture.mjs's shots. It fails when the page shows an error or offers to review.
//
//   node report-shots.mjs --cli <path to visualci> [--out out/shots]
//
// The CLI must have its screens built in (`pnpm build:local` in frontend/ before `cargo build`). PDFs are drawn by a
// stand-in `mutool` that copies the pages a "PDF" lists, as the CLI's tests do, so no MuPDF is needed and every run
// draws the same pages. Commits have fixed dates and authors, so the page shows the same commit every run.
import { execFileSync, spawnSync } from 'node:child_process'
import { chmodSync, existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { parseArgs } from 'node:util'
import { draw, imagesLoaded, SCREENS } from './local-app-screens.mjs'
import { chromium } from 'playwright'
import { STEADY_RASTER } from './raster.mjs'

const { values } = parseArgs({ options: { cli: { type: 'string' }, out: { type: 'string', default: 'out/shots' } } })
if (!values.cli) throw new Error('--cli <path to visualci> is required')
const cli = resolve(values.cli)
const out = resolve(values.out)
const fail = (message) => {
  throw new Error(`report-shots: ${message}`)
}

const MAPPING = 'local:\n  snapshots:\n    - new: out/{path}\n      reference: screenshots/{path}\n'
const NO_MOTION = `html:root *, html:root *::before, html:root *::after {
  animation: none !important; transition: none !important; caret-color: transparent !important; }`

/** A stand-in `mutool`: `-v` prints a version; `draw` copies each image the "PDF" lists, one path a line, to
 * `page-<n>.png` where `-o` says. */
const MUTOOL = `#!/bin/sh
if [ "$1" = "-v" ]; then echo "mutool version 1.0.0" >&2; exit 0; fi
prev=""; for a in "$@"; do [ "$prev" = "-o" ] && dir=$(dirname "$a"); prev="$a"; last="$a"; done
n=0; while IFS= read -r line; do case "$line" in %*) continue;; esac; n=$((n+1)); cp "$line" "$dir/page-$n.png"; done < "$last"
`

/** An invoice page, 850x1100, with `total` as its amount due: the PDF's pages. */
/** Every image on the page loaded and decoded, and the fonts ready: a thumbnail still decoding paints late. */
async function settled(page) {
  await page.evaluate(() => document.querySelectorAll('img[loading="lazy"]').forEach((i) => (i.loading = 'eager')))
  await page.waitForFunction(() => [...document.images].every((i) => i.complete), null, { timeout: 15_000 })
  await page.evaluate(() => Promise.all([...document.images].map((i) => i.decode().catch(() => {}))))
  await page.evaluate(() => document.fonts.ready)
}

async function invoice(browser, { page, total }) {
  const tab = await browser.newPage({ viewport: { width: 850, height: 1100 } })
  const row = (item, amount) => `<tr><td>${item}</td><td>${amount}</td></tr>`
  await tab.setContent(`<!doctype html><html><head><style>
    * { margin: 0; box-sizing: border-box; } body { font: 15px/1.5 Georgia, serif; color: #1f2933; padding: 72px; background: #fff; }
    h1 { font-size: 34px; margin-bottom: 4px; } .muted { color: #7b8794; margin-bottom: 48px; }
    table { width: 100%; border-collapse: collapse; margin-bottom: 40px; } td { padding: 12px 0; border-bottom: 1px solid #e4e7eb; }
    td:last-child { text-align: right; } .total { font-size: 22px; text-align: right; }
  </style></head><body><h1>Invoice INV-2041</h1><p class="muted">Acme Ltd · page ${page} of 2</p>
    <table>${row('Website redesign', '$4,200.00')}${row('Hosting, 12 months', '$480.00')}${row('Support', '$600.00')}</table>
    <p class="total">Amount due: <b>${total}</b></p></body></html>`)
  const bytes = await tab.screenshot()
  await tab.close()
  return bytes
}

/** A repository whose tests wrote `files` (path under out/ → bytes) against the committed `references`, verified with
 * `--report`: returns report.html's path. */
function run(name, references, files, bin) {
  const root = join(mkdtempSync(join(tmpdir(), 'visualci-report-')), name)
  const write = (path, bytes) => {
    mkdirSync(dirname(join(root, path)), { recursive: true })
    writeFileSync(join(root, path), bytes)
  }
  write('visualci.yml', MAPPING)
  for (const [path, bytes] of Object.entries(references)) write(`screenshots/${path}`, bytes)
  for (const [path, bytes] of Object.entries(files)) write(`out/${path}`, bytes)
  const date = '2026-11-20T15:00:00Z'
  const env = {
    ...process.env,
    GIT_AUTHOR_NAME: 'Journey', GIT_AUTHOR_EMAIL: 'journey@example.com', GIT_AUTHOR_DATE: date,
    GIT_COMMITTER_NAME: 'Journey', GIT_COMMITTER_EMAIL: 'journey@example.com', GIT_COMMITTER_DATE: date,
    PATH: `${bin}:${process.env.PATH}`,
    VISUALCI_CACHE_DIR: join(root, '..', 'cache'),
  }
  const git = (...args) => execFileSync('git', args, { cwd: root, env, encoding: 'utf8' })
  git('init', '-q', '-b', 'main')
  git('add', 'visualci.yml', 'screenshots')
  git('commit', '-qm', 'references')
  // 1 is "something changed", which is what most of these runs are for
  const verify = spawnSync(cli, ['verify', '--report'], { cwd: root, env, encoding: 'utf8' })
  const report = join(root, '.visualci', 'report.html')
  if (verify.status > 1 || !existsSync(report)) fail(`visualci verify --report (${verify.status}): ${verify.stderr}`)
  return report
}

/** A PDF for the stand-in mutool: its pages are these images, written beside it. */
function pdf(dir, name, pages) {
  mkdirSync(dir, { recursive: true })
  const paths = pages.map((bytes, i) => {
    const path = join(dir, `${name}-${i + 1}.png`)
    writeFileSync(path, bytes)
    return path
  })
  return Buffer.from(`%PDF-1.4\n${paths.join('\n')}\n`)
}

// Software raster on one thread: with the GPU, the cards' and thumbnails' rounded corners came out a shade different
// from run to run (10 Dec 2026, 51 pixels on local-report/build at 1440).
const browser = await chromium.launch({ args: STEADY_RASTER })
try {
  // A fixed folder, not a fresh one: the stand-in PDFs list their pages by path, and a PDF's bytes are in the commit
  // the page shows
  const scratch = join(tmpdir(), 'visualci-report-shots')
  rmSync(scratch, { recursive: true, force: true })
  mkdirSync(scratch)
  const bin = join(scratch, 'bin')
  mkdirSync(bin)
  writeFileSync(join(bin, 'mutool'), MUTOOL)
  chmodSync(join(bin, 'mutool'), 0o755)
  const home = await draw(browser, SCREENS.home)
  const settings = await draw(browser, SCREENS.settings)
  const pages = join(scratch, 'pages')
  const page1 = await invoice(browser, { page: 1, total: '$5,280.00' })
  const page2 = await invoice(browser, { page: 2, total: '$5,280.00' })
  const changed = run(
    'my-app',
    { 'home.png': home, 'settings.png': settings, 'invoice.pdf': pdf(pages, 'was', [page1, page2]) },
    {
      'home.png': await draw(browser, SCREENS.homeChanged),
      'settings.png': settings,
      'signup.png': await draw(browser, SCREENS.signup),
      'invoice.pdf': pdf(pages, 'now', [page1, await invoice(browser, { page: 2, total: '$5,820.00' })]),
    },
    bin,
  )
  const empty = run('my-site', { 'home.png': home }, { 'home.png': home }, bin)

  for (const theme of ['light', 'dark']) {
    for (const width of [1440, 390]) {
      const context = await browser.newContext({ viewport: { width, height: 900 }, colorScheme: theme })
      const page = await context.newPage()
      const errors = []
      page.on('pageerror', (e) => errors.push(e.message))
      page.on('console', (m) => m.type() === 'error' && errors.push(m.text()))
      const shot = async (name) => {
        await page.addStyleTag({ content: NO_MOTION })
        if (await page.getByRole('button', { name: /^(Approve|Reject)/ }).count()) fail(`${name} offers to review`)
        const path = join(out, 'local-report', name, `${width}-${theme}.png`)
        mkdirSync(dirname(path), { recursive: true })
        await settled(page)
        await page.screenshot({ path, fullPage: true })
      }
      const open = async (file, hash = '') => {
        await page.goto(`file://${file}${hash}`)
        await page.getByText('A read-only report of this run').waitFor({ timeout: 15_000 })
      }

      await open(changed)
      await page.getByText('screenshots/home', { exact: true }).first().waitFor({ timeout: 15_000 })
      await imagesLoaded(page, 3)
      await shot('build')
      const build = new URL(page.url()).hash

      // The PDF first: a view mode chosen later (diff, slider) carries over to the next snapshot opened
      await page.getByText('screenshots/invoice', { exact: true }).first().click()
      await page.waitForURL(/\/snapshots\//)
      await imagesLoaded(page, 2)
      await shot('pdf')

      await open(changed, build)
      await page.getByText('screenshots/home', { exact: true }).first().click()
      await page.waitForURL(/\/snapshots\//)
      await imagesLoaded(page, 2)
      await shot('image')
      const snapshot = new URL(page.url()).hash
      for (const mode of ['diff', 'slider']) {
        await open(changed, `${snapshot}?mode=${mode}`)
        await imagesLoaded(page, 1)
        await shot(`image-${mode}`)
      }

      await open(empty)
      await page.getByText('screenshots/home', { exact: true }).first().waitFor({ state: 'attached', timeout: 15_000 })
      await imagesLoaded(page, 0)
      await shot('no-changes')
      if (errors.length) fail(`errors on the page (${width}, ${theme}): ${errors.join('; ')}`)
      await context.close()
    }
  }
  console.log(`report-shots: ${out}/local-report`)
} finally {
  await browser.close()
}
