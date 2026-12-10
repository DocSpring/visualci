// Local VisualCI's review (sc-12046): `visualci review` in a repository with committed references, end to end in a
// browser. It fails where a step dead-ends, and writes screenshots of each screen, light and dark, to --out.
//   - the printed link opens the build (and leaves the address without its token);
//   - the changed snapshot's page shows its reference, its new image and the diff;
//   - a tab without the link is told to open it, and gets no data; a link with a wrong token doesn't sign a tab out;
//   - Approve all makes the new files the references and stages them in git.
// Usage: node journeys-local.mjs --cli <path to visualci> --out <folder>
import { spawn, execFileSync } from 'node:child_process'
import { mkdtempSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { createInterface } from 'node:readline'
import { parseArgs } from 'node:util'
import { chromium } from 'playwright'
import { draw, SCREENS } from './local-app-screens.mjs'

const { values } = parseArgs({
  options: {
    cli: { type: 'string' },
    out: { type: 'string', default: 'out/local' },
    // Widths to shoot the build and snapshot pages at (`390,1440` for a design review)
    widths: { type: 'string', default: '1280' },
  },
})
const widths = values.widths.split(',').map(Number)
if (!values.cli) throw new Error('--cli <path to visualci> is required')
// The CLI runs in the test repository, so a path relative to here must be made absolute first
const cli = resolve(values.cli)
mkdirSync(values.out, { recursive: true })

const fail = (message) => {
  throw new Error(`journeys-local: ${message}`)
}

/** Where the tests write screenshots, and where their references are. */
const MAPPING = 'local:\n  snapshots:\n    - new: out/{path}\n      reference: screenshots/{path}\n'

/** A repository with two committed references, and a test run that changed one, left one as it was and added one:
 * app screens the size real tests write (1280x800), drawn by `browser`. */
async function repository(browser) {
  const root = join(mkdtempSync(join(tmpdir(), 'visualci-local-')), 'my-app')
  const write = async (path, screen) => {
    mkdirSync(dirname(join(root, path)), { recursive: true })
    writeFileSync(join(root, path), await draw(browser, screen))
  }
  mkdirSync(root, { recursive: true })
  writeFileSync(join(root, 'visualci.yml'), MAPPING)
  await write('screenshots/home.png', SCREENS.home)
  await write('screenshots/settings.png', SCREENS.settings)
  await write('out/home.png', SCREENS.homeChanged)
  await write('out/settings.png', SCREENS.settings)
  await write('out/signup.png', SCREENS.signup)
  const git = (...args) => execFileSync('git', args, { cwd: root, encoding: 'utf8' })
  git('init', '-q')
  git('-c', 'user.name=Journey', '-c', 'user.email=journey@example.com', 'add', 'visualci.yml', 'screenshots')
  git('-c', 'user.name=Journey', '-c', 'user.email=journey@example.com', 'commit', '-qm', 'references')
  return { root, git }
}

/** Waits until the page shows at least `count` images, every one of them loaded. Lazy images below the fold load
 * too, since the screenshots are of the whole page, and each is decoded, so the screenshot shows it. */
async function imagesLoaded(page, count) {
  await page.evaluate(() => document.querySelectorAll('img[loading="lazy"]').forEach((i) => (i.loading = 'eager')))
  await page.waitForFunction(
    (n) => {
      const imgs = [...document.querySelectorAll('main img')]
      return imgs.length >= n && imgs.every((i) => i.complete && i.naturalWidth > 0)
    },
    count,
    { timeout: 15_000 },
  )
  // decoding="async": loaded isn't yet painted, so decode each before the screenshot
  await page.evaluate(() => Promise.all([...document.querySelectorAll('main img')].map((i) => i.decode().catch(() => {}))))
}

/** Starts `visualci review` and resolves with its link once it prints it. */
function review(root) {
  const child = spawn(cli, ['review', '--port', '0'], { cwd: root, stdio: ['ignore', 'pipe', 'inherit'] })
  return new Promise((resolve, reject) => {
    child.on('error', reject)
    child.on('exit', (code) => reject(new Error(`visualci review exited (${code}) before printing its link`)))
    createInterface({ input: child.stdout }).once('line', (line) => {
      const link = /http:\/\/127\.0\.0\.1:\d+\/#t=[0-9a-f]{64}/.exec(line)?.[0]
      if (!link) reject(new Error(`no link in ${JSON.stringify(line)}`))
      else resolve({ child, link })
    })
  })
}

const browser = await chromium.launch()
const { root, git } = await repository(browser)
const { child, link } = await review(root)
const base = link.split('/#')[0]
try {
  for (const [scheme, width] of ['light', 'dark'].flatMap((scheme) => widths.map((w) => [scheme, w]))) {
    const shot = (name) => join(values.out, `${name}-${scheme}${widths.length > 1 ? `-${width}` : ''}.png`)
    const context = await browser.newContext({ viewport: { width, height: 860 }, colorScheme: scheme })
    const page = await context.newPage()
    const errors = []
    page.on('pageerror', (e) => errors.push(e.message))
    await page.goto(link)
    await page.getByText('screenshots/home', { exact: true }).first().waitFor({ timeout: 15_000 })
    if (page.url().includes('#t=')) fail('the token stayed in the address')
    if (!page.url().endsWith('/local/my-app/builds/1')) fail(`the link went to ${page.url()}`)
    await imagesLoaded(page, 2)
    await page.screenshot({ path: shot('build'), fullPage: true })

    await page.getByText('screenshots/home', { exact: true }).first().click()
    await page.waitForURL(/\/snapshots\//)
    await imagesLoaded(page, 2)
    await page.screenshot({ path: shot('snapshot'), fullPage: true })
    if (errors.length) fail(`errors on the page: ${errors.join('; ')}`)
    await context.close()
  }

  // A tab that never had the link: told to open it, and given nothing.
  const stranger = await browser.newContext({ viewport: { width: 1280, height: 860 } })
  const page = await stranger.newPage()
  await page.goto(`${base}/local/my-app/builds/1`)
  await page.getByText('Open the link from your terminal').waitFor({ timeout: 15_000 })
  if (await page.getByText('screenshots/signup').count()) fail('a page without the token showed the build')
  await page.screenshot({ path: join(values.out, 'no-link.png') })
  await stranger.close()

  // Approve all: the new files become the references, staged.
  const reviewer = await browser.newContext({ viewport: { width: 1280, height: 860 } })
  const tab = await reviewer.newPage()
  await tab.goto(link)
  await tab.getByText('screenshots/home', { exact: true }).first().waitFor({ timeout: 15_000 })
  // Another site sends the tab to a link with a token that isn't this server's: the working one stays.
  await tab.goto(`${base}/#t=${'0'.repeat(64)}`)
  await tab.getByText('screenshots/home', { exact: true }).first().waitFor({ timeout: 15_000 })
  await tab.getByRole('button', { name: /^Approve all$/ }).click()
  await tab.getByText('approved', { exact: true }).first().waitFor({ timeout: 15_000 })
  await tab.screenshot({ path: join(values.out, 'approved.png'), fullPage: true })
  await reviewer.close()
  const same = (a, b) => readFileSync(join(root, a)).equals(readFileSync(join(root, b)))
  if (!same('screenshots/home.png', 'out/home.png')) fail('approving left home.png as it was')
  if (!same('screenshots/signup.png', 'out/signup.png')) fail('approving added no signup.png')
  const staged = git('diff', '--cached', '--name-only')
  for (const file of ['screenshots/home.png', 'screenshots/signup.png']) {
    if (!staged.includes(file)) fail(`${file} isn't staged: ${staged}`)
  }
  console.log(`journeys-local: passed; screenshots in ${values.out}`)
} finally {
  await browser.close()
  child.kill('SIGINT')
}
