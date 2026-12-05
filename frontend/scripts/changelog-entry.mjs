// Changelog entries (scripts/changelog.mjs).
//
//   node scripts/changelog-entry.mjs <slug> ["the entry's Markdown"]
//     Writes content/changelog/<day>-<HHMM>-<slug>.md with New Zealand's date and time now (the next free minute when
//     an entry already has this one), and prints its path. Without the text, the file holds a placeholder, which the
//     build refuses until it's replaced.
//
//   node scripts/changelog-entry.mjs --check-new [file ...]
//     For CI: fails when an entry a pull request adds is dated before yesterday in New Zealand, so an entry that
//     waited in a pull request moves to the day it merges (rename it with a new name from this script).
import { readdir, writeFile } from 'node:fs/promises'
import { basename, join } from 'node:path'
import { ENTRY, PLACEHOLDER, changelogDir } from './changelog.mjs'

/** New Zealand's date and time at `when`: { day: '2026-12-05', minutes: 870 }. */
function nzNow(when = new Date()) {
  const p = Object.fromEntries(
    new Intl.DateTimeFormat('en-CA', { timeZone: 'Pacific/Auckland', year: 'numeric', month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit', hourCycle: 'h23' })
      .formatToParts(when)
      .map((x) => [x.type, x.value]),
  )
  return { day: `${p.year}-${p.month}-${p.day}`, minutes: Number(p.hour) * 60 + Number(p.minute) }
}

const args = process.argv.slice(2)

if (args[0] === '--check-new') {
  const yesterday = nzNow(new Date(Date.now() - 24 * 3600 * 1000)).day
  const stale = args.slice(1).map((f) => basename(f)).filter((name) => {
    const m = name.match(ENTRY)
    return m && m[1] < yesterday
  })
  if (stale.length) {
    console.error(
      `Changelog entries dated before ${yesterday} (New Zealand), which would land under a past day:\n  ${stale.join('\n  ')}\n` +
        'Rename each to today: `git mv` it to the name `node scripts/changelog-entry.mjs <slug>` gives (then delete the new file).',
    )
    process.exit(1)
  }
  console.log(`Changelog: ${args.length - 1} new entr${args.length === 2 ? 'y' : 'ies'}, none dated before ${yesterday}.`)
  process.exit(0)
}

const [slug, text] = args
if (!slug) {
  console.error('usage: node scripts/changelog-entry.mjs <slug> ["the entry\'s Markdown"]')
  process.exit(2)
}
const { day, minutes } = nzNow()
const taken = new Set((await readdir(changelogDir)).map((n) => n.slice(0, 15)))
let t = minutes
const prefix = (m) => `${day}-${String(Math.floor(m / 60)).padStart(2, '0')}${String(m % 60).padStart(2, '0')}`
while (taken.has(prefix(t)) && t < 24 * 60 - 1) t++
const name = `${prefix(t)}-${slug}.md`
if (!ENTRY.test(name)) {
  console.error(`${name}: the slug is lowercase words joined by hyphens`)
  process.exit(2)
}
const path = join(changelogDir, name)
await writeFile(path, `${(text ?? PLACEHOLDER).trim()}\n`, { flag: 'wx' })
console.log(path)
