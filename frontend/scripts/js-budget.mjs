// The script each page loads before it can draw (its entry chunk and the chunks it imports, from the build's manifest:
// the prerender removes docs.html itself), gzipped, held under a budget so it can't creep back (sc-11292: an app page's
// was 315 KB, then 255 once the landing page, the comments' Markdown and the icon weights nobody draws came off it).
// Lower a budget when its page goes down; raising one is a decision for the pull request that needs it, with the
// numbers this prints.
//   node scripts/js-budget.mjs [dist]
import { existsSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import { gzipSync } from 'node:zlib'

/** Each page's budget, in KB gzipped: the app's pages, the landing page and the docs, by their entry in the build. */
const BUDGETS = { 'index.html': 258, 'landing.html': 163, 'docs.html': 165 }

const dist = process.argv[2] ?? 'dist'
const manifestPath = join(dist, '.vite', 'manifest.json')
if (!existsSync(manifestPath)) fail(`no ${manifestPath}: run the build first (vite.config.ts writes it)`)
const manifest = JSON.parse(readFileSync(manifestPath, 'utf8'))

/** An entry's script and every chunk it imports statically: what the page loads (and preloads) before it draws. */
function initial(key, seen = new Set()) {
  const chunk = manifest[key]
  if (!chunk || seen.has(chunk.file)) return seen
  seen.add(chunk.file)
  for (const k of chunk.imports ?? []) initial(k, seen)
  return seen
}

let over = false
for (const [page, budget] of Object.entries(BUDGETS)) {
  if (!manifest[page]?.isEntry) fail(`${page} isn't an entry in the build's manifest: its budget in scripts/js-budget.mjs names a page the build no longer has`)
  const rows = [...initial(page)].map((f) => {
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

function fail(message) {
  console.error(`js-budget: ${message}`)
  process.exit(1)
}
