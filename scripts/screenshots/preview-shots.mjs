// A preview's first look (scripts/agents/preview.sh): the page its sign-in link opens, at 390 and 1440 wide, light and
// dark, full height, as PNGs for the agent to read before it hands the link to anyone. Nathan, 7 Dec 2026: "can't you
// visually see it", the second wrong try at a change an agent hadn't looked at.
//
//   node preview-shots.mjs <sign-in link> <folder>    prints each PNG's path
import { mkdirSync } from 'node:fs'
import { join } from 'node:path'
import { chromium } from 'playwright'
import { unstick } from './unstick.mjs'

const [link, out] = process.argv.slice(2)
if (!link || !out) {
  console.error('usage: node preview-shots.mjs <sign-in link> <folder>')
  process.exit(2)
}
mkdirSync(out, { recursive: true })
const browser = await chromium.launch(process.env.CHROME_PATH ? { executablePath: process.env.CHROME_PATH } : {})
try {
  for (const width of [390, 1440]) {
    for (const theme of ['light', 'dark']) {
      const ctx = await browser.newContext({ viewport: { width, height: 900 }, colorScheme: theme, reducedMotion: 'reduce' })
      const page = await ctx.newPage()
      // The link signs in, then moves on to the page the setup chose
      await page.goto(link)
      await page.waitForURL((url) => !url.pathname.endsWith('/preview.html'), { timeout: 30_000 })
      await page.waitForLoadState('networkidle')
      await page.evaluate(() => document.fonts.ready)
      await unstick(page)
      const file = join(out, `${width}-${theme}.png`)
      await page.screenshot({ path: file, fullPage: true })
      console.log(file)
      await ctx.close()
    }
  }
} finally {
  await browser.close()
}
