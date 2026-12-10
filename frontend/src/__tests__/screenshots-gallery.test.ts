// @vitest-environment node
// /screenshots/: each screen's title and description come from visualci.yml's gallery.entries (in the manifest), and
// screenTitle names only a screen with no title there.
import { afterEach, describe, expect, it, vi } from 'vitest'
import type { Screen } from 'visualci-gallery/render'
import { productionGallery } from '../../scripts/screenshots-gallery.mjs'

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
