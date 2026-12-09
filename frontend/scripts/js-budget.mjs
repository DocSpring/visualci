// The script an app page loads before it can draw (index.html's module script and the chunks it preloads), gzipped,
// held under a budget so it can't creep back (sc-11292: 315 KB, then 250 KB once the landing page, the comments'
// Markdown and the icon weights nobody draws came off it). Lower BUDGET_KB when it goes down; raising it is a decision
// for the pull request that needs it, with the numbers this prints.
//   node scripts/js-budget.mjs [dist]
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { gzipSync } from 'node:zlib'

const BUDGET_KB = 255

const dist = process.argv[2] ?? 'dist'
const html = readFileSync(join(dist, 'index.html'), 'utf8')
const files = [...new Set([...html.matchAll(/<(?:script type="module"[^>]*\ssrc|link rel="modulepreload"[^>]*\shref)="\/(assets\/[^"]+\.js)"/g)].map((m) => m[1]))]
if (!files.some((f) => f.startsWith('assets/main-'))) throw new Error(`no app script in ${dist}/index.html`)
const rows = files.map((f) => {
  const body = readFileSync(join(dist, f))
  return { file: f, raw: body.length / 1024, gzip: gzipSync(body, { level: 9 }).length / 1024 }
})
rows.sort((a, b) => b.gzip - a.gzip)
for (const r of rows) console.log(`${r.gzip.toFixed(1).padStart(7)} KB gzip ${r.raw.toFixed(0).padStart(6)} KB  ${r.file}`)
const total = rows.reduce((t, r) => t + r.gzip, 0)
console.log(`${total.toFixed(1).padStart(7)} KB gzip in all, budget ${BUDGET_KB} KB`)
if (total > BUDGET_KB) {
  console.error(`An app page's script is ${total.toFixed(1)} KB gzipped, over its ${BUDGET_KB} KB budget: load what you added when it shows (lazy), or say in the pull request why every page needs it and raise BUDGET_KB.`)
  process.exit(1)
}
