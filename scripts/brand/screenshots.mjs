// Marketing screenshots of production visualci.com (landing sections and docs pages), light and dark, at 1440 px
// wide and 2x, taken headlessly. Never with anyone's own browser.
//
//   node screenshots.mjs <out-dir>
//
// App screenshots come from the dogfood capture script (scripts/screenshots/capture.mjs) against a seeded server.
import { chromium } from 'playwright'
const out = process.argv[2]
const b = await chromium.launch()
for (const theme of ['light', 'dark']) {
  const ctx = await b.newContext({ viewport: { width: 1440, height: 900 }, deviceScaleFactor: 2, colorScheme: theme })
  await ctx.addInitScript(t => { try { localStorage.setItem('vci-theme', t) } catch {} }, theme)
  const p = await ctx.newPage()
  await p.goto('https://visualci.com/', { waitUntil: 'networkidle' })
  await p.addStyleTag({ content: '*,*::before,*::after{animation:none!important;transition:none!important}' })
  await p.evaluate(() => document.fonts.ready)
  await p.screenshot({ path: `${out}/landing-hero-${theme}.png` })
  await p.screenshot({ path: `${out}/landing-full-${theme}.png`, fullPage: true })
  await p.addStyleTag({ content: '.lp-nav{position:static!important}' })
  for (const id of ['agents', 'snapshots', 'pages', 'pricing']) {
    const el = await p.$(`#${id}`)
    if (el) await el.screenshot({ path: `${out}/landing-${id}-${theme}.png` })
    else console.log('missing', id)
  }
  for (const [name, path] of [['docs-agents', '/docs/agents/'], ['docs-pdfs', '/docs/pdfs/'], ['docs-quick-start', '/docs/quick-start/']]) {
    await p.goto('https://visualci.com' + path, { waitUntil: 'networkidle' })
    await p.evaluate(() => document.fonts.ready)
    await p.screenshot({ path: `${out}/${name}-${theme}.png` })
  }
  await ctx.close()
}
await b.close()
