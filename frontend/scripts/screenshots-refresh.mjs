// Draws a built site's /screenshots/ again from production's gallery manifest: `node scripts/screenshots-refresh.mjs
// <dist>` rewrites <dist>/screenshots/index.html and <dist>/screenshots.md in place. The site is built before the same
// commit's VisualCI build publishes its screenshots, titles and descriptions, so the page it prerendered shows the
// previous build's; CI's site-gallery job runs this once production's manifest names that commit's build (it waits for
// it), then deploys the site again.
import { readFile, writeFile } from 'node:fs/promises'
import { join } from 'node:path'

import { productionGallery, refreshPage } from './screenshots-gallery.mjs'

const dist = process.argv[2]
if (!dist) throw new Error('usage: node scripts/screenshots-refresh.mjs <dist>')
const files = { html: join(dist, 'screenshots', 'index.html'), markdown: join(dist, 'screenshots.md') }
// Production's manifest names the builds it's drawn from: wait for this commit's (CI's visual job has just sent it),
// so the page isn't drawn from the build before. Up to 8 minutes, then drawn from what's there, with a warning.
const commit = process.env.GITHUB_SHA
let gallery = await productionGallery()
for (let waited = 0; commit && !gallery.commits.includes(commit) && waited < 480; waited += 20) {
  await new Promise((resolve) => setTimeout(resolve, 20_000))
  gallery = await productionGallery()
}
if (commit && !gallery.commits.includes(commit)) {
  console.log(`::warning::production's gallery hasn't reached ${commit.slice(0, 12)}: drawn from ${gallery.commits.map((c) => c.slice(0, 12)).join(', ') || 'no build it names'}`)
}
const page = refreshPage(await readFile(files.html, 'utf8'), await readFile(files.markdown, 'utf8'), gallery)
await writeFile(files.html, page.html)
await writeFile(files.markdown, page.markdown)
console.log(`drew /screenshots/ again (${gallery.shots} screenshots, ${gallery.keys.length} screens)`)
