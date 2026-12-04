// The changelog (content/changelog.md), for scripts/prerender.mjs: /changelog/ lists what changed for people using
// VisualCI, newest day first, with its Markdown copy at /changelog.md and an Atom feed at /changelog/feed.xml.
//
// The file has front matter (title, description), an intro paragraph, then one section per day: `## 2026-12-05`
// (a New Zealand date, like the blog's), each a list of changes. Days must be newest first, each once, each with at
// least one entry; a day that breaks that fails the build, so a mistake never ships.
import { execFileSync } from 'node:child_process'
import { readFile } from 'node:fs/promises'
import { join } from 'node:path'
import { SITE, root } from './docs-source.mjs'
import { formatDate } from './blog.mjs'

export const changelogFile = join(root, 'content/changelog.md')
const DAY = /^\d{4}-\d{2}-\d{2}$/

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

export function parseChangelog(source) {
  const file = 'content/changelog.md'
  const match = source.match(/^---\n([\s\S]*?)\n---\n([\s\S]*)$/)
  if (!match) throw new Error(`${file} has no front matter`)
  const meta = {}
  for (const line of match[1].split('\n')) {
    const kv = line.match(/^(\w+):\s*(.*)$/)
    if (kv) meta[kv[1]] = kv[2].replace(/^"(.*)"$/, '$1')
  }
  for (const key of ['title', 'description']) if (!meta[key]) throw new Error(`${file} has no ${key}`)
  const [intro, ...sections] = match[2].split(/^## /m)
  const days = sections.map((section) => {
    const [heading, ...rest] = section.split('\n')
    const day = heading.trim()
    if (!DAY.test(day) || Number.isNaN(Date.parse(day)) || new Date(`${day}T00:00:00Z`).toISOString().slice(0, 10) !== day) throw new Error(`${file}: a day's heading is its date (## 2026-12-05), not "## ${day}"`)
    const body = rest.join('\n').trim()
    if (!/^- /m.test(body)) throw new Error(`${file}: ${day} has no entries`)
    const date = `${day}T00:00:00${nzOffset(day)}`
    return { day, body, date, updated: date }
  })
  if (!days.length) throw new Error(`${file} has no days`)
  for (let i = 1; i < days.length; i++) {
    if (days[i].day >= days[i - 1].day) throw new Error(`${file}: days go newest first, each once (${days[i].day} follows ${days[i - 1].day})`)
  }
  return { title: meta.title, description: meta.description, intro: intro.trim(), days, updated: days[0].date }
}

/** The changelog, with `updated`: when the file last changed in git, so a line added later in the day updates the
 * feed (feed readers look at <updated>). Without git history (a shallow checkout that doesn't reach it), midnight of
 * the newest day. */
export async function loadChangelog() {
  const log = parseChangelog(await readFile(changelogFile, 'utf8'))
  let committed = ''
  try {
    committed = execFileSync('git', ['log', '-1', '--format=%cI', '--', changelogFile], { cwd: root, encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] }).trim()
  } catch {
    // not a git checkout
  }
  return withUpdated(log, committed)
}

/** Set `updated` on the log and its newest day: the later of `committed` (an ISO time) and the newest day's start. */
export function withUpdated(log, committed) {
  const newest = log.days[0]
  const updated = committed && Date.parse(committed) > Date.parse(newest.date) ? committed : newest.date
  return { ...log, updated, days: [{ ...newest, updated }, ...log.days.slice(1)] }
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
