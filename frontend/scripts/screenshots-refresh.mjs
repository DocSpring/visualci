// Draws a built site's /screenshots/ again from production's gallery manifest: `node scripts/screenshots-refresh.mjs
// <dist>` rewrites <dist>/screenshots/index.html and <dist>/screenshots.md in place. The site is built before the same
// commit's VisualCI build publishes its screenshots, titles and descriptions, so the page it prerendered shows the
// previous build's; CI's site-gallery job runs this once that build is processed, then deploys the site again.
import { readFile, writeFile } from 'node:fs/promises'
import { join } from 'node:path'

import { productionGallery, refreshPage } from './screenshots-gallery.mjs'

const dist = process.argv[2]
if (!dist) throw new Error('usage: node scripts/screenshots-refresh.mjs <dist>')
const files = { html: join(dist, 'screenshots', 'index.html'), markdown: join(dist, 'screenshots.md') }
const gallery = await productionGallery()
const page = refreshPage(await readFile(files.html, 'utf8'), await readFile(files.markdown, 'utf8'), gallery)
await writeFile(files.html, page.html)
await writeFile(files.markdown, page.markdown)
console.log(`drew /screenshots/ again (${gallery.shots} screenshots, ${gallery.keys.length} screens)`)
