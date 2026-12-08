// The changelog, for scripts/prerender.mjs: /changelog/ lists what changed for people using VisualCI, newest day
// first, with its Markdown copy at /changelog.md and an Atom feed at /changelog/feed.xml.
//
// content/changelog.md holds the front matter (title, description) and the intro. Each change is its own file in
// content/changelog/, named `<day>-<HHMM>-<slug>.md` with the New Zealand date and time it was written
// (`2026-12-05-1430-sign-ups-open.md`; `node scripts/changelog-entry.mjs <slug>` makes one), and holds the entry's
// Markdown, without the list dash. The build groups them by day, newest day first and a day's newest entry first (two
// written in the same minute: by slug, Z to A), so two pull requests never touch the same line. A file that breaks
// the naming fails the build, so a mistake never ships. A day's feed <updated> is its newest entry's time. CI fails a
// pull request whose new entry is dated before yesterday (`changelog-entry.mjs --check-new`), so an entry that waited
// in a pull request moves to the day it merges. A blank line inside an entry makes that day's list loose (every item
// a paragraph), as in any Markdown list.
import { readFile, readdir } from 'node:fs/promises'
import { join } from 'node:path'
import { SITE, root } from './docs-source.mjs'
import { formatDate } from './blog.mjs'

export const changelogFile = join(root, 'content/changelog.md')
export const changelogDir = join(root, 'content/changelog')
const DAY = /^\d{4}-\d{2}-\d{2}$/
export const PLACEHOLDER = 'What changed, for the people using VisualCI, with a link to its docs.'
export const ENTRY = /^(\d{4}-\d{2}-\d{2})-([01]\d|2[0-3])([0-5]\d)-[a-z0-9]+(?:-[a-z0-9]+)*\.md$/

/** The UTC offset New Zealand had at the start of a day (`+13:00` in summer, `+12:00` in winter). Clocks change at 2
 * or 3 a.m., so midnight is always unambiguous. */
export function nzOffset(day) {
  for (const offset of ['+13:00', '+12:00']) {
    const parts = new Intl.DateTimeFormat('en-CA', { timeZone: 'Pacific/Auckland', year: 'numeric', month: '2-digit', day: '2-digit', hour: '2-digit', hourCycle: 'h23' })
      .formatToParts(new Date(`${day}T00:00:00${offset}`))
    const get = (type) => parts.find((p) => p.type === type).value
    if (`${get('year')}-${get('month')}-${get('day')}` === day && get('hour') === '00') return offset
  }
  throw new Error(`no New Zealand offset for ${day}`)
}

/** The changelog from its header file's text and its entries (`{ name, text }`, a file name and its contents). */
export function parseChangelog(source, entries) {
  const file = 'content/changelog.md'
  const match = source.match(/^---\n([\s\S]*?)\n---\n([\s\S]*)$/)
  if (!match) throw new Error(`${file} has no front matter`)
  const meta = {}
  for (const line of match[1].split('\n')) {
    const kv = line.match(/^(\w+):\s*(.*)$/)
    if (kv) meta[kv[1]] = kv[2].replace(/^"(.*)"$/, '$1')
  }
  for (const key of ['title', 'description']) if (!meta[key]) throw new Error(`${file} has no ${key}`)
  if (/^## /m.test(match[2])) throw new Error(`${file} holds only the intro: each change is a file in content/changelog/`)
  const byDay = new Map()
  for (const { name, text } of entries) {
    const where = `content/changelog/${name}`
    const m = name.match(ENTRY)
    if (!m) throw new Error(`${where}: an entry is named <day>-<HHMM>-<slug>.md (2026-12-05-1430-sign-ups-open.md)`)
    const day = m[1]
    if (!DAY.test(day) || Number.isNaN(Date.parse(day)) || new Date(`${day}T00:00:00Z`).toISOString().slice(0, 10) !== day) throw new Error(`${where}: ${day} isn't a date`)
    const body = text.trim()
    if (!body) throw new Error(`${where} is empty`)
    if (/^([-*+] |\d+[.)] |#)/.test(body)) throw new Error(`${where}: write the entry's text alone, with no list dash or heading`)
    if (body === PLACEHOLDER) throw new Error(`${where} still holds the placeholder: write what changed`)
    if (!byDay.has(day)) byDay.set(day, [])
    byDay.get(day).push({ name, body, time: `${day}T${m[2]}:${m[3]}:00${nzOffset(day)}` })
  }
  if (!byDay.size) throw new Error('content/changelog/ has no entries')
  const days = [...byDay.keys()].sort().reverse().map((day) => {
    const list = byDay.get(day).sort((a, b) => (a.name < b.name ? 1 : -1))
    const date = `${day}T00:00:00${nzOffset(day)}`
    return { day, body: list.map((e) => `- ${e.body.replace(/\n/g, '\n  ')}`).join('\n'), date, updated: list[0].time }
  })
  return { title: meta.title, description: meta.description, intro: match[2].trim(), days, updated: days[0].updated }
}

/** The changelog, from content/changelog.md and the entries in content/changelog/. */
export async function loadChangelog() {
  const files = (await readdir(changelogDir, { withFileTypes: true })).filter((f) => !f.name.startsWith('.'))
  const other = files.find((f) => !f.isFile())
  if (other) throw new Error(`content/changelog/${other.name}: the folder holds only entry files`)
  const entries = await Promise.all(files.map(async ({ name }) => ({ name, text: await readFile(join(changelogDir, name), 'utf8') })))
  return parseChangelog(await readFile(changelogFile, 'utf8'), entries)
}

/** The newest entry file (its name and text), by name: the day and time it was written. */
export async function newestEntry() {
  const names = (await readdir(changelogDir)).filter((n) => ENTRY.test(n)).sort()
  const name = names.at(-1)
  return { name, text: await readFile(join(changelogDir, name), 'utf8') }
}

const escapeHtml = (s) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;')

/** The page: the intro, then each day as a dated heading (with an anchor: /changelog/#2026-12-05) and its list.
 * `render` turns Markdown into HTML (marked). */
export async function changelogHtml(log, render) {
  const days = []
  for (const d of log.days) {
    days.push(`<h2 id="${d.day}"><time datetime="${d.day}">${formatDate(d.day)}</time></h2>\n${await render(d.body)}`)
  }
  return `${await render(log.intro)}\n${days.join('\n')}`
}

/** The Markdown copy: the same days, headed by their dates written out. */
export function changelogMarkdown(log) {
  return [log.intro, ...log.days.map((d) => `## ${formatDate(d.day)}\n\n${d.body}`)].join('\n\n')
}

/** The Atom feed: one entry per day, with that day's changes as HTML and absolute links. */
export async function changelogFeed(log, render) {
  const absolute = (html) => html.replace(/(href|src)="\/(?!\/)/g, `$1="${SITE}/`)
  const entries = []
  for (const d of log.days) {
    entries.push(`  <entry>
    <title>${escapeHtml(formatDate(d.day))}</title>
    <link rel="alternate" type="text/html" href="${SITE}/changelog/#${d.day}"/>
    <id>${SITE}/changelog/#${d.day}</id>
    <published>${d.date}</published>
    <updated>${d.updated}</updated>
    <content type="html">${escapeHtml(absolute(await render(d.body)))}</content>
  </entry>`)
  }
  return `<?xml version="1.0" encoding="utf-8"?>
<feed xmlns="http://www.w3.org/2005/Atom">
  <title>VisualCI changelog</title>
  <subtitle>${escapeHtml(log.description)}</subtitle>
  <link rel="self" type="application/atom+xml" href="${SITE}/changelog/feed.xml"/>
  <link rel="alternate" type="text/html" href="${SITE}/changelog/"/>
  <id>${SITE}/changelog/</id>
  <author><name>VisualCI</name></author>
  <updated>${log.updated}</updated>
${entries.join('\n')}
</feed>
`
}
