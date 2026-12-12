import { afterEach, describe, expect, it } from 'vitest'
import { cleanup } from '@testing-library/react'
import { PageImages } from '../components/PageImages'
import type { PageRow } from '../api/types'
import { renderWithComments } from './render'

const page: PageRow = {
  position: 0,
  op: 'unchanged',
  state: 'unchanged',
  head_index: 0,
  base_index: 0,
  head_url: 'https://blobs.test/head.png',
  base_url: 'https://blobs.test/base.png',
  overlay_url: null,
  expired: false,
  base_size: [800, 1600],
  head_size: [800, 1600],
  diff: null,
  text_diff: [],
}

afterEach(cleanup)

const view = () =>
  renderWithComments(<PageImages page={page} mode="side" highlight="off" onExpired={() => {}} name="scans/a" kind="pdf" />)

// An unchanged page is its image with no caption: the snapshot's and the page's pills already say it's unchanged (or,
// for a PDF that changed but draws the same pixels, what differed). Nathan, 9 Dec 2026: "you don't need the No changes
// text in there, you already show an unchanged badge above".
describe('an unchanged page', () => {
  it('shows its image with no caption', () => {
    const { container } = view()
    expect(container.querySelector('figure img')).toBeTruthy()
    expect(container.querySelector('figcaption')).toBeNull()
  })
})
