// The changelog (content/changelog.md), for scripts/prerender.mjs: /changelog/ lists what changed for people using
// VisualCI, newest day first, with its Markdown copy at /changelog.md and an Atom feed at /changelog/feed.xml.
//
// The file has front matter (title, description), an intro paragraph, then one section per day: `## 2026-12-05`
// (a New Zealand date, like the blog's), each a list of changes. Days must be newest first, each once, each with at
// least one entry; a day that breaks that fails the build, so a mistake never ships.
import { readFile } from 'node:fs/promises'
import { join } from 'node:path'
import { SITE, root } from './docs-source.mjs'
import { formatDate } from './blog.mjs'

export const changelogFile = join(root, 'content/changelog.md')
const DAY = /^\d{4}-\d{2}-\d{2}$/

/** The UTC offset New Zealand had on a day (`+13:00` in summer, `+12:00` in winter). */
export function nzOffset(day) {
  const name = new Date(`${day}T12:00:00Z`).toLocaleString('en-US', { timeZone: 'Pacific/Auckland', timeZoneName: 'longOffset' })
  const m = name.match(/GMT([+-]\d{2}:\d{2})/)
  if (!m) throw new Error(`no New Zealand offset for ${day}`)
  return m[1]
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
    if (!DAY.test(day) || Number.isNaN(Date.parse(day))) throw new Error(`${file}: a day's heading is its date (## 2026-12-05), not "## ${day}"`)
    const body = rest.join('\n').trim()
    if (!/^- /m.test(body)) throw new Error(`${file}: ${day} has no entries`)
    return { day, body, date: `${day}T00:00:00${nzOffset(day)}` }
  })
  if (!days.length) throw new Error(`${file} has no days`)
  for (let i = 1; i < days.length; i++) {
    if (days[i].day >= days[i - 1].day) throw new Error(`${file}: days go newest first, each once (${days[i].day} follows ${days[i - 1].day})`)
  }
  return { title: meta.title, description: meta.description, intro: intro.trim(), days }
}

export async function loadChangelog() {
  return parseChangelog(await readFile(changelogFile, 'utf8'))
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
    <updated>${d.date}</updated>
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
  <updated>${log.days[0].date}</updated>
${entries.join('\n')}
</feed>
`
}
