// `visualci report`'s page (Local VisualCI, sc-12046), opened from the file the CLI writes, as people open it from a
// CI artifact: the build list with the read-only banner (and as a CI job makes it, whose banner says to fetch the run
// first), a changed image (side by side, diff, slider), a PDF's page, and a run with no changes. Taken at 1440 and 390
// px wide, light and dark, as `local-report/<page>/<width>-<theme>.png` under --out, beside capture.mjs's shots. It
// fails when the page shows an error or offers to review. And `visualci review` of the same run fetched from CI, as
// `local-review/fetched/…`, `fetched-fork/…` (a fork's run, reviewed at a later commit) and `fetched-other-commit/…`
// (the repository's own run, reviewed at a later commit), with `signed-out/…` (opened without the link's token) and
// `stopped/…` (the server gone), `snapshot/…` (a changed page, with "Also accept this version"), and
// `help/local-review/fetched-fork/run/1440-light.png` the fork's help open, `help/local-review/snapshot/variant/…` the
// variant's (cropped as help-shots.mjs crops the app's). `local-review/staged/…` is that review after Approve all,
// with the notice that says what's staged and the command to commit it; `local-review/staged/1280-light-2x.png` is
// the docs' frontend/public/docs/local/review-staged.png. `local-comment/pull-request/635-light-2x.png` is the pull
// request comment of a run with 1 changed, 1 added and 1 unchanged (local-comment.mjs), and the docs'
// frontend/public/docs/local/comment.png.
//
//   node report-shots.mjs --cli <path to visualci> [--out out/shots] [--text <dir>]
//
// --text saves the text each shot shows, as capture.mjs's --text does, for unshot.mjs.
//
// The CLI must have its screens built in (`pnpm build:local` in frontend/ before `cargo build`). PDFs are drawn by a
// stand-in `mutool` that copies the pages a "PDF" lists, as the CLI's tests do, so no MuPDF is needed and every run
// draws the same pages. Commits have fixed dates and authors, so the page shows the same commit every run.
import { execFileSync, spawnSync } from 'node:child_process'
import { chmodSync, existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { parseArgs } from 'node:util'
import { draw, imagesLoaded, review, SCREENS } from './local-app-screens.mjs'
import { showComment, writeComment } from './local-comment.mjs'
import { chromium } from 'playwright'
import { STEADY_RASTER } from './raster.mjs'
import { decodeImages } from './paint.mjs'
import { saveShotText } from './shot-text.mjs'

const { values } = parseArgs({ options: { cli: { type: 'string' }, out: { type: 'string', default: 'out/shots' }, text: { type: 'string' } } })
if (!values.cli) throw new Error('--cli <path to visualci> is required')
const cli = resolve(values.cli)
const out = resolve(values.out)
const fail = (message) => {
  throw new Error(`report-shots: ${message}`)
}

const MAPPING = 'local:\n  snapshots:\n    - new: out/{path}\n      reference: screenshots/{path}\n'
const NO_MOTION = `html:root *, html:root *::before, html:root *::after {
  animation: none !important; transition: none !important; caret-color: transparent !important; }`

/** A stand-in `mutool`: `-v` prints a version; `draw` copies each image the PDF names on a `%page <path>` line to
 * `page-<n>.png` where `-o` says. */
const MUTOOL = `#!/bin/sh
if [ "$1" = "-v" ]; then echo "mutool version 1.0.0" >&2; exit 0; fi
prev=""; for a in "$@"; do [ "$prev" = "-o" ] && dir=$(dirname "$a"); prev="$a"; last="$a"; done
n=0; while IFS= read -r line; do case "$line" in "%page "*) n=$((n+1)); cp "\${line#%page }" "$dir/page-$n.png";; esac; done < "$last"
`

/** Every image on the page loaded and decoded, and the fonts ready: a thumbnail still decoding paints late. */
async function settled(page) {
  await page.evaluate(() => document.querySelectorAll('img[loading="lazy"]').forEach((i) => (i.loading = 'eager')))
  await page.waitForFunction(() => [...document.images].every((i) => i.complete), null, { timeout: 15_000 })
  await decodeImages(page)
  await page.evaluate(() => document.fonts.ready)
}

/** The review page's notice after approving, with the commit command shown as text. */
async function stagedShown(page) {
  await page.locator('.staged-notice').getByText('git commit -m "Update visual references"', { exact: true })
    .waitFor({ timeout: 15_000 })
}

/** An invoice page, 850x1100, with `total` as its amount due: the PDF's pages. */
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

/** What the CLI and git run with in a test repository: fixed authors and dates (so its commits are the same every
 * run), the stand-in mutool, and CI set only when `ci`. */
function environment(root, bin, ci = false) {
  const date = '2026-11-20T15:00:00Z'
  const env = {
    ...process.env,
    GIT_AUTHOR_NAME: 'Journey', GIT_AUTHOR_EMAIL: 'journey@example.com', GIT_AUTHOR_DATE: date,
    GIT_COMMITTER_NAME: 'Journey', GIT_COMMITTER_EMAIL: 'journey@example.com', GIT_COMMITTER_DATE: date,
    PATH: `${bin}:${process.env.PATH}`,
    VISUALCI_CACHE_DIR: join(root, '..', 'cache'),
  }
  delete env.CI
  if (ci) env.CI = 'true'
  return env
}

/** A run's results as `visualci fetch` leaves them, from the repository of `report` (see `run`): the tests' files
 * gone, `fetched.json` beside the manifest. `fork` makes the run a fork's pull request's, and `moved` adds a commit
 * after the run's, so the review needs `--any-commit`. Starts `visualci review` there: its child and link. */
function fetched(report, bin, { fork = false, moved = false } = {}) {
  const root = dirname(dirname(report))
  const env = environment(root, bin)
  const git = (...args) => execFileSync('git', args, { cwd: root, env, encoding: 'utf8' })
  rmSync(join(root, 'out'), { recursive: true, force: true })
  const commit = git('rev-parse', 'HEAD').trim()
  const run = 'https://github.com/acme/my-app/actions/runs/12345678'
  const branch = fork ? 'fix-invoice-total' : 'main'
  writeFileSync(join(root, '.visualci', 'fetched.json'), JSON.stringify({ run, commit, artifacts: ['visualci-results'], branch, fork, trusted: !fork }))
  if (moved) {
    writeFileSync(join(root, 'NOTES.md'), 'Later work\n')
    git('add', 'NOTES.md')
    git('commit', '-qm', 'later work')
  }
  return review(cli, root, [...(moved ? ['--any-commit'] : []), ...(fork ? ['--trust-fork'] : [])], env)
}

/** A repository whose tests wrote `files` (path under out/ → bytes) against the committed `references`, verified with
 * `--report`: returns report.html's path. `ci` makes it as a CI job does (CI=true), whose banner says to fetch the run
 * first; otherwise CI is unset, so a run of this script in CI shoots the local wording too. */
function run(name, references, files, bin, ci = false) {
  const root = join(mkdtempSync(join(tmpdir(), 'visualci-report-')), name)
  const write = (path, bytes) => {
    mkdirSync(dirname(join(root, path)), { recursive: true })
    writeFileSync(join(root, path), bytes)
  }
  write('visualci.yml', MAPPING)
  for (const [path, bytes] of Object.entries(references)) write(`screenshots/${path}`, bytes)
  for (const [path, bytes] of Object.entries(files)) write(`out/${path}`, bytes)
  const env = environment(root, bin, ci)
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

/** A PDF for the stand-in mutool: its pages are these images, written beside it. A real PDF (PDF readers find its
 * letter-size pages), naming each page's image on a `%page <path>` comment line. */
function pdf(dir, name, pages) {
  mkdirSync(dir, { recursive: true })
  const paths = pages.map((bytes, i) => {
    const path = join(dir, `${name}-${i + 1}.png`)
    writeFileSync(path, bytes)
    return path
  })
  let out = `%PDF-1.4\n${paths.map((p) => `%page ${p}\n`).join('')}`
  const kids = paths.map((_, i) => `${i + 3} 0 R`).join(' ')
  const objects = [
    '<< /Type /Catalog /Pages 2 0 R >>',
    `<< /Type /Pages /Kids [${kids}] /Count ${paths.length} >>`,
    ...paths.map(() => '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>'),
  ]
  const offsets = objects.map((object, i) => {
    const at = Buffer.byteLength(out)
    out += `${i + 1} 0 obj\n${object}\nendobj\n`
    return at
  })
  const xref = Buffer.byteLength(out)
  out += `xref\n0 ${objects.length + 1}\n0000000000 65535 f \n`
  out += offsets.map((at) => `${String(at).padStart(10, '0')} 00000 n \n`).join('')
  out += `trailer\n<< /Size ${objects.length + 1} /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`
  return Buffer.from(out)
}

// Software raster on one thread: with the GPU, the cards' and thumbnails' rounded corners came out a shade different
// from run to run (10 Dec 2026, 51 pixels on local-report/build at 1440).
const browser = await chromium.launch({ args: STEADY_RASTER })
const servers = []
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
  const references = { 'home.png': home, 'settings.png': settings, 'invoice.pdf': pdf(pages, 'was', [page1, page2]) }
  const files = {
    'home.png': await draw(browser, SCREENS.homeChanged),
    'settings.png': settings,
    'signup.png': await draw(browser, SCREENS.signup),
    'invoice.pdf': pdf(pages, 'now', [page1, await invoice(browser, { page: 2, total: '$5,820.00' })]),
  }
  const changed = run('my-app', references, files, bin)
  // The same run made by a CI job, as its artifact's reader opens it
  const fromCi = run('my-app', references, files, bin, true)
  const empty = run('my-site', { 'home.png': home }, { 'home.png': home }, bin)
  // `visualci review` of that run fetched from CI: at its commit, and a fork's at another
  servers.push(await fetched(run('my-app', references, files, bin), bin))
  servers.push(await fetched(run('my-app', references, files, bin), bin, { fork: true, moved: true }))
  servers.push(await fetched(run('my-app', references, files, bin), bin, { moved: true }))
  const [plain, fork, otherCommit] = servers
  // Approved once, by the first shot of it; the others open it after
  const staged = await fetched(run('my-app', references, files, bin), bin)
  servers.push(staged)
  let approved = false
  // The pull request comment of a run with one of each: home changed, signup added, settings unchanged
  const small = run('my-app', { 'home.png': home, 'settings.png': settings }, {
    'home.png': files['home.png'], 'settings.png': settings, 'signup.png': files['signup.png'],
  }, bin)
  const smallRoot = dirname(dirname(small))
  const commentDir = join(scratch, 'comment')
  const markdown = writeComment(cli, smallRoot, environment(smallRoot, bin), commentDir, fail)
  if (!markdown.includes('[run #28](') || !markdown.includes('1 changed, 1 added, 1 unchanged')) {
    fail(`the comment isn't the one the docs show:\n${markdown}`)
  }

  // A (?)'s help on its own, as help-shots.mjs shoots the app's: `help/local-review/<key>/1440-light.png`
  const helpShot = async (page, label, key) => {
    await page.getByRole('button', { name: label }).first().click()
    const tip = page.getByRole('tooltip').first()
    await tip.waitFor({ timeout: 15_000 })
    await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))))
    const box = await tip.boundingBox()
    const help = join('help', 'local-review', key)
    mkdirSync(join(out, help), { recursive: true })
    // Room for the arrow, as help-shots.mjs leaves
    const clip = { x: Math.max(0, box.x - 10), y: Math.max(0, box.y - 10), width: box.width + 20, height: box.height + 20 }
    await page.screenshot({ path: join(out, help, '1440-light.png'), clip })
    if (values.text) await saveShotText(page, join(resolve(values.text), help, '1440-light.txt'), tip)
    await page.keyboard.press('Escape')
  }

  for (const theme of ['light', 'dark']) {
    for (const width of [1440, 390]) {
      const context = await browser.newContext({ viewport: { width, height: 900 }, colorScheme: theme })
      const page = await context.newPage()
      const errors = []
      page.on('pageerror', (e) => errors.push(e.message))
      page.on('console', (m) => m.type() === 'error' && errors.push(m.text()))
      // `<part>/<name>/<width>-<theme>.png` under --out, and the text it shows under --text
      const save = async (part, name) => {
        await page.addStyleTag({ content: NO_MOTION })
        await settled(page)
        const path = join(out, part, name, `${width}-${theme}.png`)
        mkdirSync(dirname(path), { recursive: true })
        await page.screenshot({ path, fullPage: true })
        if (values.text) await saveShotText(page, join(resolve(values.text), part, name, `${width}-${theme}.txt`))
      }
      const shot = async (name) => {
        if (await page.getByRole('button', { name: /^(Approve|Reject)/ }).count()) fail(`${name} offers to review`)
        await save('local-report', name)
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

      await open(fromCi)
      await page.getByText('visualci fetch', { exact: true }).waitFor({ timeout: 15_000 })
      await imagesLoaded(page, 3)
      await shot('ci-build')

      // The review page of a fetched run: its notice, plain and amber
      const states = [['fetched', plain], ['fetched-fork', fork], ['fetched-other-commit', otherCommit]]
      for (const [name, server] of states) {
        await page.goto(server.link)
        await page.getByText('CI run 12345678', { exact: true }).first().waitFor({ timeout: 15_000 })
        await page.getByText('screenshots/home', { exact: true }).first().waitFor({ timeout: 15_000 })
        await imagesLoaded(page, 3)
        await save('local-review', name)
        // A fork's run: its help, which says why to check every change
        if (server === fork && width === 1440 && theme === 'light') await helpShot(page, 'About this run', 'fetched-fork/run')
      }

      // A changed page of the review: "Also accept this version", whose (?) says it writes a variant beside the
      // reference and stages it
      await page.goto(plain.link)
      await page.getByText('screenshots/home', { exact: true }).first().click()
      await page.waitForURL(/\/snapshots\//)
      await page.getByRole('button', { name: 'Also accept this version' }).first().waitFor({ timeout: 15_000 })
      await imagesLoaded(page, 2)
      await save('local-review', 'snapshot')
      if (width === 1440 && theme === 'light') await helpShot(page, 'What does this do?', 'snapshot/variant')

      // The review server's page without the link's token, and after the server has gone: their failed loads are the
      // point, so the browser's errors for them don't count
      const before = errors.length
      // The token the fetched shot left can take the page on to the build (inside the shell, with its header) before
      // it's cleared: clear it, then open the server's home afresh, which shows the gate on its own
      const home = new URL(plain.link).origin + '/'
      await page.goto(home)
      await page.evaluate(() => sessionStorage.clear())
      await page.goto('about:blank')
      await page.goto(home)
      await page.locator('.gate').waitFor({ timeout: 15_000 })
      if (await page.locator('.topbar').count()) fail('the signed-out review shows the shell')
      await page.getByText('Open the link from your terminal', { exact: true }).waitFor({ timeout: 15_000 })
      await save('local-review', 'signed-out')
      await page.route('**/api/local/info', (route) => route.abort())
      await page.goto('about:blank') // the link differs only in its hash: going straight there wouldn't load the page
      await page.goto(plain.link)
      await page.getByText('The review server stopped', { exact: true }).waitFor({ timeout: 30_000 })
      if (await page.locator('.topbar').count()) fail('the stopped review shows the shell')
      await save('local-review', 'stopped')
      await page.unroute('**/api/local/info')
      errors.length = before

      // After Approve all: what's staged, and the commit command beside its Copy button
      await page.goto(staged.link)
      await page.getByText('screenshots/home', { exact: true }).first().waitFor({ timeout: 15_000 })
      if (!approved) {
        await page.getByRole('button', { name: /^Approve all$/ }).click()
        approved = true
      }
      await stagedShown(page)
      await imagesLoaded(page, 3)
      await save('local-review', 'staged')

      await open(empty)
      await page.getByText('screenshots/home', { exact: true }).first().waitFor({ state: 'attached', timeout: 15_000 })
      await imagesLoaded(page, 0)
      await shot('no-changes')
      if (errors.length) fail(`errors on the page (${width}, ${theme}): ${errors.join('; ')}`)
      await context.close()
    }
  }
  // The docs' images: the staged review at 1280 by 860 at 2x, as the review docs show it, and the comment
  const docs = await browser.newContext({ viewport: { width: 1280, height: 860 }, deviceScaleFactor: 2 })
  const tab = await docs.newPage()
  await tab.goto(staged.link)
  await stagedShown(tab)
  await imagesLoaded(tab, 3)
  await tab.addStyleTag({ content: NO_MOTION })
  await settled(tab)
  await tab.screenshot({ path: join(out, 'local-review', 'staged', '1280-light-2x.png') })
  await docs.close()
  // A comment column about as wide as GitHub's, at 2x: 1270 px, as the docs show it
  const github = await browser.newContext({ viewport: { width: 635, height: 100 }, deviceScaleFactor: 2 })
  const comment = await github.newPage()
  await showComment(comment, commentDir, markdown)
  await decodeImages(comment)
  mkdirSync(join(out, 'local-comment', 'pull-request'), { recursive: true })
  await comment.screenshot({ path: join(out, 'local-comment', 'pull-request', '635-light-2x.png'), fullPage: true })
  await github.close()
  console.log(`report-shots: ${out}/local-report`)
} finally {
  for (const server of servers) server.child.kill()
  await browser.close()
}
