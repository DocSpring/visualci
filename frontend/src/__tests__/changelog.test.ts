// @vitest-environment node
import { describe, expect, it } from 'vitest'
import { marked } from 'marked'
import { readFile, readdir } from 'node:fs/promises'
import { join } from 'node:path'
import { changelogDir, changelogFeed, changelogHtml, changelogMarkdown, loadChangelog, nzOffset, parseChangelog, PLACEHOLDER } from '../../scripts/changelog.mjs'

const header = '---\ntitle: Changelog\ndescription: What changed.\n---\n\nIntro with the [feed](/changelog/feed.xml).\n'
/** The changelog from entries written `name: text`, one per line. */
const log = (...entries: string[]) => parseChangelog(header, entries.map((e) => ({ name: e.slice(0, e.indexOf(': ')), text: e.slice(e.indexOf(': ') + 2) })))
const render = async (md: string) => await marked.parse(md)

describe('changelog', () => {
  it('reads one section per day, newest first, dated in New Zealand time', () => {
    const l = log('2026-07-01-0900-winter.md: Winter.', '2026-12-05-1000-signups.md: Sign-ups are open.')
    expect(l.days.map((d) => d.day)).toEqual(['2026-12-05', '2026-07-01'])
    expect(l.days[0].date).toBe('2026-12-05T00:00:00+13:00')
    expect(l.days[1].date).toBe('2026-07-01T00:00:00+12:00')
    expect(nzOffset('2026-12-05')).toBe('+13:00')
  })

  it('dates a day from its local midnight, also on the days the clocks change', () => {
    expect(nzOffset('2026-09-27')).toBe('+12:00') // summer time starts at 2 a.m.
    expect(nzOffset('2026-09-28')).toBe('+13:00')
    expect(nzOffset('2026-04-05')).toBe('+13:00') // summer time ends at 3 a.m.
    expect(nzOffset('2026-04-06')).toBe('+12:00')
  })

  it("dates each day's feed entry from its newest entry's time", async () => {
    const l = log('2026-12-05-0900-a.md: a', '2026-12-05-1530-c.md: c', '2026-12-04-0900-b.md: b')
    const feed = await changelogFeed(l, render)
    expect(l.updated).toBe('2026-12-05T15:30:00+13:00')
    expect(feed).toContain('<published>2026-12-05T00:00:00+13:00</published>\n    <updated>2026-12-05T15:30:00+13:00</updated>')
    expect(feed).toContain('<published>2026-12-04T00:00:00+13:00</published>\n    <updated>2026-12-04T09:00:00+13:00</updated>')
  })

  it("orders a day's entries newest first, whatever order the files come in", () => {
    const l = log('2026-12-05-0900-early.md: Early.', '2026-12-05-1430-late.md: Late,\nover two lines.', '2026-12-04-2359-yesterday.md: Yesterday.')
    expect(l.days.map((d) => d.day)).toEqual(['2026-12-05', '2026-12-04'])
    expect(l.days[0].body).toBe('- Late,\n  over two lines.\n- Early.')
  })

  it('refuses misnamed, misdated, empty or dashed entries, and days left in the header', () => {
    expect(() => log('2026-12-05-signups.md: a')).toThrow(/named <day>-<HHMM>-<slug>/)
    expect(() => log('2026-12-05-2460-signups.md: a')).toThrow(/named <day>-<HHMM>-<slug>/)
    expect(() => log('2026-12-05-1000-Sign_ups.md: a')).toThrow(/named <day>-<HHMM>-<slug>/)
    expect(() => log('2026-02-30-1000-signups.md: a')).toThrow(/isn't a date/)
    expect(() => log('2026-12-05-1000-signups.md:  ')).toThrow(/is empty/)
    expect(() => log('2026-12-05-1000-signups.md: - a')).toThrow(/no list dash/)
    expect(() => log('2026-12-05-1000-signups.md: 1. a')).toThrow(/no list dash/)
    expect(() => log('2026-12-05-1000-signups.md: + a')).toThrow(/no list dash/)
    expect(() => log(`2026-12-05-1000-signups.md: ${PLACEHOLDER}`)).toThrow(/placeholder/)
    expect(() => log()).toThrow(/no entries/)
    expect(() => parseChangelog(`${header}\n## 2026-12-05\n\n- a\n`, [{ name: '2026-12-05-1000-a.md', text: 'a' }])).toThrow(/only the intro/)
  })

  it('shows each day as a dated heading with an anchor, and writes the dates out in the Markdown copy', async () => {
    const l = log('2026-12-05-1000-signups.md: Sign-ups are open.')
    const html = await changelogHtml(l, render)
    expect(html).toContain('<h2 id="2026-12-05"><time datetime="2026-12-05">5 December 2026</time></h2>')
    expect(html).toContain('<li>Sign-ups are open.</li>')
    expect(changelogMarkdown(l)).toContain('## 5 December 2026\n\n- Sign-ups are open.')
  })

  it('makes an Atom entry per day with absolute links', async () => {
    const l = log('2026-12-05-1000-docs.md: See [the docs](/docs/).')
    const feed = await changelogFeed(l, render)
    expect(feed).toContain('<id>https://visualci.com/changelog/#2026-12-05</id>')
    expect(feed).toContain('<published>2026-12-05T00:00:00+13:00</published>')
    expect(feed).toContain('<updated>2026-12-05T10:00:00+13:00</updated>')
    expect(feed).toContain('href=&quot;https://visualci.com/docs/&quot;')
  })

  it('parses the real changelog', async () => {
    const real = await loadChangelog()
    expect(real.days.length).toBeGreaterThan(0)
  })

  // The page's screenshot stops at a fixed day (scripts/screenshots/pages.mjs, CHANGELOG_UNTIL), so this checks the
  // newest entry instead: it's on the page, under its day's heading, first.
  it('shows the newest real entry first on the page', async () => {
    const names = (await readdir(changelogDir)).filter((n) => n.endsWith('.md')).sort()
    const newest = names.at(-1) as string
    const real = await loadChangelog()
    const html = await changelogHtml(real, render)
    const text = (h: string) => h.replace(/<[^>]+>/g, '').replace(/\s+/g, ' ').trim()
    const entry = text(await marked.parseInline((await readFile(join(changelogDir, newest), 'utf8')).trim()))
    const day = newest.slice(0, 10)
    expect(real.days[0].day).toBe(day)
    const after = html.slice(html.indexOf(`<h2 id="${day}">`))
    expect(text(after.slice(0, after.indexOf('</li>')))).toContain(entry.slice(0, 60))
  })
})
