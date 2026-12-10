// Realistic app screens for the local review journey (journeys-local.mjs) and the report's shots (report-shots.mjs): a small product's pages, drawn at
// 1280x800 by the browser, so the review screens are shot with images the size real tests write.
import { spawn } from 'node:child_process'
import { createInterface } from 'node:readline'

/** One screen's page: a top bar, a heading, a few cards and a call to action in `cta`'s colour. */
function html({ title, lead, cards, cta, ctaText }) {
  const card = (c) => `<div class="card"><h3>${c}</h3><p>Updated 3 minutes ago · 12 items</p><div class="bar"></div></div>`
  return `<!doctype html><html><head><style>
    * { box-sizing: border-box; margin: 0; }
    body { font: 15px/1.5 system-ui, sans-serif; color: #1f2933; background: #f5f7fa; }
    header { display: flex; align-items: center; gap: 28px; height: 60px; padding: 0 40px; background: #fff;
      border-bottom: 1px solid #e4e7eb; }
    header b { font-size: 18px; } header span { color: #616e7c; }
    main { padding: 48px 40px; }
    h1 { font-size: 32px; margin-bottom: 8px; } .lead { color: #52606d; margin-bottom: 32px; max-width: 640px; }
    .grid { display: grid; grid-template-columns: repeat(3, 1fr); gap: 20px; margin-bottom: 36px; }
    .card { background: #fff; border: 1px solid #e4e7eb; border-radius: 10px; padding: 22px; height: 170px; }
    .card h3 { font-size: 17px; } .card p { color: #7b8794; margin: 6px 0 22px; }
    .bar { height: 10px; border-radius: 5px; background: linear-gradient(90deg, #cbd2d9 62%, #e4e7eb 62%); }
    .cta { display: inline-block; padding: 12px 26px; border-radius: 8px; color: #fff; font-weight: 600; }
  </style></head><body>
    <header><b>Acme</b><span>Dashboard</span><span>Projects</span><span>Settings</span></header>
    <main><h1>${title}</h1><p class="lead">${lead}</p>
      <div class="grid">${cards.map(card).join('')}</div>
      <span class="cta" style="background:${cta}">${ctaText}</span></main>
  </body></html>`
}

const HOME = {
  title: 'Welcome back',
  lead: 'Your projects, their latest runs and what needs a look today.',
  cards: ['Website', 'Mobile app', 'Billing'],
  cta: '#2563eb',
  ctaText: 'New project',
}

/** The screens: home as committed and as the tests now draw it (one changed region: its button), settings
 * unchanged, and signup new. */
export const SCREENS = {
  home: HOME,
  homeChanged: { ...HOME, cta: '#16a34a', ctaText: 'Create a project' },
  settings: {
    title: 'Settings',
    lead: 'Your account, your team and how you are billed.',
    cards: ['Profile', 'Team', 'Billing'],
    cta: '#2563eb',
    ctaText: 'Save changes',
  },
  signup: {
    title: 'Create your account',
    lead: 'Start free. Invite your team when you are ready.',
    cards: ['Free', 'Team', 'Business'],
    cta: '#ea580c',
    ctaText: 'Sign up',
  },
}

/** Draws `screen` at 1280x800 with the browser and returns the PNG's bytes. */
export async function draw(browser, screen) {
  const page = await browser.newPage({ viewport: { width: 1280, height: 800 } })
  await page.setContent(html(screen))
  const bytes = await page.screenshot()
  await page.close()
  return bytes
}

/** Waits until the page shows at least `count` images, every one of them loaded. Lazy images below the fold load
 * too, since the screenshots are of the whole page, and each is decoded, so the screenshot shows it. */
export async function imagesLoaded(page, count) {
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
  await page.evaluate(() => document.fonts.ready)
}

/** Starts `visualci review` (`cli`) in `root` with `args`, and resolves with its link once it prints it. */
export function review(cli, root, args = [], env = process.env) {
  const child = spawn(cli, ['review', '--port', '0', ...args], { cwd: root, env, stdio: ['ignore', 'pipe', 'inherit'] })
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
