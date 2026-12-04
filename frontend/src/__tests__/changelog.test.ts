// @vitest-environment node
import { describe, expect, it } from 'vitest'
import { marked } from 'marked'
import { changelogFeed, changelogHtml, changelogMarkdown, loadChangelog, nzOffset, parseChangelog, withUpdated } from '../../scripts/changelog.mjs'

const log = (days: string) => parseChangelog(`---\ntitle: Changelog\ndescription: What changed.\n---\n\nIntro with the [feed](/changelog/feed.xml).\n\n${days}`)
const render = async (md: string) => await marked.parse(md)

describe('changelog', () => {
  it('reads one section per day, newest first, dated in New Zealand time', () => {
    const l = log('## 2026-12-05\n\n- Sign-ups are open.\n\n## 2026-07-01\n\n- Winter.\n')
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

  it('updates the newest day and the feed when a line is added later that day', async () => {
    const l = withUpdated(log('## 2026-12-05\n\n- a\n\n## 2026-12-04\n\n- b\n'), '2026-12-05T15:30:00+13:00')
    const feed = await changelogFeed(l, render)
    expect(feed).toContain('<published>2026-12-05T00:00:00+13:00</published>\n    <updated>2026-12-05T15:30:00+13:00</updated>')
    expect(feed).toContain('<published>2026-12-04T00:00:00+13:00</published>\n    <updated>2026-12-04T00:00:00+13:00</updated>')
    expect(withUpdated(l, '2026-12-01T00:00:00Z').updated).toBe('2026-12-05T00:00:00+13:00') // never before the newest day
  })

  it('refuses days out of order, repeated, undated or empty', () => {
    expect(() => log('## 2026-12-04\n\n- a\n\n## 2026-12-05\n\n- b\n')).toThrow(/newest first/)
    expect(() => log('## 2026-12-05\n\n- a\n\n## 2026-12-05\n\n- b\n')).toThrow(/newest first/)
    expect(() => log('## 5 December\n\n- a\n')).toThrow(/heading is its date/)
    expect(() => log('## 2026-02-30\n\n- a\n')).toThrow(/heading is its date/)
    expect(() => log('## 2026-12-05\n\nNo list here.\n')).toThrow(/no entries/)
    expect(() => log('')).toThrow(/no days/)
  })

  it('shows each day as a dated heading with an anchor, and writes the dates out in the Markdown copy', async () => {
    const l = log('## 2026-12-05\n\n- Sign-ups are open.\n')
    const html = await changelogHtml(l, render)
    expect(html).toContain('<h2 id="2026-12-05"><time datetime="2026-12-05">5 December 2026</time></h2>')
    expect(html).toContain('<li>Sign-ups are open.</li>')
    expect(changelogMarkdown(l)).toContain('## 5 December 2026\n\n- Sign-ups are open.')
  })

  it('makes an Atom entry per day with absolute links', async () => {
    const l = log('## 2026-12-05\n\n- See [the docs](/docs/).\n')
    const feed = await changelogFeed(l, render)
    expect(feed).toContain('<id>https://visualci.com/changelog/#2026-12-05</id>')
    expect(feed).toContain('<published>2026-12-05T00:00:00+13:00</published>')
    expect(feed).toContain('<updated>2026-12-05T00:00:00+13:00</updated>')
    expect(feed).toContain('href=&quot;https://visualci.com/docs/&quot;')
  })

  it('parses the real changelog', async () => {
    const real = await loadChangelog()
    expect(real.days.length).toBeGreaterThan(0)
  })
})
