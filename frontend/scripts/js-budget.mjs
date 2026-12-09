// The script each page loads before it can draw (its module script and the chunks it preloads), gzipped, held under a
// budget so it can't creep back (sc-11292: an app page's was 315 KB, then 253 once the landing page, the comments'
// Markdown and the icon weights nobody draws came off it). Lower a budget when its page goes down; raising it is a decision
// for the pull request that needs it, with the numbers this prints.
//   node scripts/js-budget.mjs [dist]
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { gzipSync } from 'node:zlib'

/** Each page's budget, in KB gzipped: the app's pages (index.html), the landing page and the docs. */
const BUDGETS = { 'index.html': 255, 'landing.html': 163, 'docs.html': 165 }

const dist = process.argv[2] ?? 'dist'
let over = false
for (const [page, budget] of Object.entries(BUDGETS)) {
  const html = readFileSync(join(dist, page), 'utf8')
  const tags = /<(?:script type="module"[^>]*\ssrc|link rel="modulepreload"[^>]*\shref)="\/(assets\/[^"]+\.js)"/g
  const files = [...new Set([...html.matchAll(tags)].map((m) => m[1]))]
  if (!files.length) throw new Error(`no module script in ${dist}/${page}`)
  const rows = files.map((f) => {
    const body = readFileSync(join(dist, f))
    return { file: f, raw: body.length / 1024, gzip: gzipSync(body, { level: 9 }).length / 1024 }
  })
  rows.sort((a, b) => b.gzip - a.gzip)
  console.log(page)
  for (const r of rows) console.log(`${r.gzip.toFixed(1).padStart(7)} KB gzip ${r.raw.toFixed(0).padStart(6)} KB  ${r.file}`)
  const total = rows.reduce((t, r) => t + r.gzip, 0)
  console.log(`${total.toFixed(1).padStart(7)} KB gzip in all, budget ${budget} KB\n`)
  if (total > budget) {
    console.error(`${page}'s script is ${total.toFixed(1)} KB gzipped, over its ${budget} KB budget: load what you added when it shows (lazy), or say in the pull request why every page needs it and raise its budget.`)
    over = true
  }
}
if (over) process.exit(1)
