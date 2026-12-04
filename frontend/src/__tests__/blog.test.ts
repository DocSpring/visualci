// @vitest-environment node
import { describe, expect, it } from 'vitest'
import { atomFeed, loadPosts, parsePost, postJsonLd, postMetaHtml, sortPosts } from '../../scripts/blog.mjs'

const post = (slug: string, date: string) =>
  parsePost(slug, `---\ntitle: ${slug}\ndescription: A post.\ndate: ${date}\nauthor: Nathan Broadbent\n---\n\nBody.\n`)

describe('blog', () => {
  it('needs a publish time with a timezone, not just a date', () => {
    expect(() => post('a', '2026-12-04')).toThrow(/time and timezone/)
    expect(() => post('a', '2026-12-04T18:18:16')).toThrow(/time and timezone/)
    expect(post('a', '2026-12-04T18:18:16+13:00').time).toBe(Date.parse('2026-12-04T05:18:16Z'))
    expect(post('a', '2026-12-04T05:18:16Z').day).toBe('2026-12-04')
  })

  it('sorts by publish time across timezones, then by slug', () => {
    const posts = [
      post('a-early', '2026-12-04T03:49:04+13:00'),
      post('z-late', '2026-12-04T18:18:16+13:00'),
      post('b-utc', '2026-12-04T05:00:00Z'), // 18:00 in New Zealand: between the two
      post('a-same', '2026-12-04T05:00:00Z'),
    ]
    expect(sortPosts(posts).map((p) => p.slug)).toEqual(['z-late', 'a-same', 'b-utc', 'a-early'])
  })

  it('shows the day as written and puts the full time in <time>, the feed and JSON-LD', () => {
    const p = post('a', '2026-12-04T03:49:04+13:00')
    expect(postMetaHtml(p)).toContain('<time datetime="2026-12-04T03:49:04+13:00">4 December 2026</time>')
    expect(postJsonLd(p)).toContain('"datePublished":"2026-12-04T03:49:04+13:00"')
    const feed = atomFeed([p], new Map([['a', '<p>Body.</p>']]))
    expect(feed).toContain('<published>2026-12-04T03:49:04+13:00</published>')
    expect(feed).toContain('<updated>2026-12-04T03:49:04+13:00</updated>')
  })

  it("points the feed and JSON-LD at the post's generated card", () => {
    const p = post('a', '2026-12-04T03:49:04+13:00')
    expect(postJsonLd(p)).toContain('"image":["https://visualci.com/og/blog/a.png"]')
    expect(atomFeed([p], new Map([['a', '<p>Body.</p>']]))).toContain('<media:thumbnail url="https://visualci.com/og/blog/a.png" width="1200" height="630"/>')
  })

  it('lists the WeasyPrint case study before the starter kit published earlier that day', async () => {
    const slugs = (await loadPosts()).map((p) => p.slug)
    expect(slugs.indexOf('weasyprint-case-study')).toBeLessThan(slugs.indexOf('laravel-rust-starter-kit'))
    expect(slugs.indexOf('laravel-rust-starter-kit')).toBeLessThan(slugs.indexOf('laravel-rust-rewrite'))
  })
})
