// Runs capture.mjs N times (default 5) on the same server and checks every screenshot is byte-for-byte the same each
// time. Any difference is a flaky page to fix before VisualCI relies on it.
//
//   node stable.mjs [--runs 5] [--base-url http://127.0.0.1:5151] [--only <substring>]
import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { readFileSync, readdirSync, rmSync, statSync } from 'node:fs'
import { join, relative } from 'node:path'

const argv = process.argv.slice(2)
let runs = 5
const pass = []
for (let i = 0; i < argv.length; i++) {
  if (argv[i] === '--runs') runs = Number(argv[++i])
  else pass.push(argv[i])
}

function files(dir) {
  return readdirSync(dir).flatMap((f) => {
    const p = join(dir, f)
    return statSync(p).isDirectory() ? files(p) : [p]
  })
}

const hashes = []
for (let run = 1; run <= runs; run++) {
  const out = `out/stable/${run}`
  rmSync(out, { recursive: true, force: true })
  execFileSync('node', ['capture.mjs', '--out', out, ...pass], { stdio: 'inherit' })
  const map = new Map()
  for (const f of files(out)) map.set(relative(out, f), createHash('sha256').update(readFileSync(f)).digest('hex'))
  hashes.push(map)
}
const flaky = []
for (const [name, hash] of hashes[0]) {
  const runsWith = hashes.map((m) => m.get(name))
  if (runsWith.some((h) => h !== hash)) flaky.push(name)
}
if (flaky.length) {
  console.error(`${flaky.length} of ${hashes[0].size} screenshots differ between runs:\n  ${flaky.join('\n  ')}`)
  console.error('Compare them under out/stable/<run>/.')
  process.exit(1)
}
console.log(`all ${hashes[0].size} screenshots identical across ${runs} runs`)
