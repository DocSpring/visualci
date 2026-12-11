// @vitest-environment node
// /screenshots/: each screen's title and description come from visualci.yml's gallery.entries (in the manifest), and
// screenTitle names only a screen with no title there.
import { afterEach, describe, expect, it, vi } from 'vitest'
import type { Screen } from '@visualci-com/gallery/render'
import { GALLERY_END, GALLERY_START, productionGallery, refreshPage } from '../../scripts/screenshots-gallery.mjs'

const item = (name: string, extra: Record<string, string> = {}) => ({
  name: `screenshots/app/${name}/1440-light`,
  platform: 'chrome-linux',
  url: `https://app.visualci.com/g/docspring/visualci/screenshots/app/${name}/1440-light.png`,
  width: 1440,
  height: 900,
  ...extra,
})

afterEach(() => vi.unstubAllGlobals())

describe('/screenshots/', () => {
  it("shows each screen's entry, and a title from its name where it has none", async () => {
    const manifest = {
      project: 'docspring/visualci',
      groups: [
        {
          name: 'App',
          items: [
            item('org', { title: 'Organization', description: 'Its projects, and how to get started.' }),
            item('org/settings', { title: 'Organization settings' }),
            item('billing/free'),
          ],
        },
      ],
    }
    vi.stubGlobal('fetch', async () => new Response(JSON.stringify(manifest)))
    const { model, html } = await productionGallery()
    const screens = model.groups[0].screens.map((s: Screen) => [s.title, s.caption])
    // In order of the titles shown: "Billing, free" from the name, then the two entries.
    expect(screens).toEqual([
      ['Billing, free', null],
      ['Organization', 'Its projects, and how to get started.'],
      ['Organization settings', null],
    ])
    expect(html).toContain('Its projects, and how to get started.')
  })
})

describe('/screenshots/ drawn again after the build publishes', () => {
  it('replaces the markup, the page data and the Markdown copy, and nothing else', async () => {
    const manifest = { project: 'docspring/visualci', groups: [{ name: 'App', items: [item('org', { title: 'Organization', description: 'Its projects.' })] }] }
    vi.stubGlobal('fetch', async () => new Response(JSON.stringify(manifest)))
    const gallery = await productionGallery()
    const old = `${GALLERY_START}<div>Org</div>${GALLERY_END}`
    const data = JSON.stringify({ slug: 'screenshots', html: `<p>Lede</p>${old}` }).replace(/</g, '\\u003c')
    const html = `<head></head><main><p>Lede</p>${old}</main><script id="docs-data" type="application/json">${data}</script><footer/>`
    const markdown = '# Screenshots\n\n> Every screen.\n\nSource: https://visualci.com/screenshots/\n\nOld copy\n'
    const page = refreshPage(html, markdown, gallery)
    expect(page.html).toContain(`<main><p>Lede</p>${GALLERY_START}${gallery.html}${GALLERY_END}</main>`)
    expect(page.html).not.toContain('<div>Org</div>')
    expect(page.html.endsWith('</script><footer/>')).toBe(true)
    const json = JSON.parse(/<script id="docs-data" type="application\/json">([\s\S]*?)<\/script>/.exec(page.html)![1])
    expect(json).toEqual({ slug: 'screenshots', html: `<p>Lede</p>${GALLERY_START}${gallery.html}${GALLERY_END}` })
    expect(page.markdown).toMatch(/^# Screenshots\n\n> Every screen\.\n\nSource: https:\/\/visualci\.com\/screenshots\/\n\nVisualCI's own screenshots/)
    expect(page.markdown).toContain('- Organization (Its projects): [desktop, light]')
    expect(page.markdown).not.toContain('Old copy')
  })

  it('fails on a page without the gallery markers', async () => {
    vi.stubGlobal('fetch', async () => new Response(JSON.stringify({ project: 'x', groups: [{ name: 'App', items: [item('org')] }] })))
    const gallery = await productionGallery()
    expect(() => refreshPage('<main></main>', 'Source: x\n', gallery)).toThrow(/has no <!-- gallery -->/)
  })
})
