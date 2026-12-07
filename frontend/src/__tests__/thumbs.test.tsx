import { afterEach, describe, expect, it, vi } from 'vitest'
import { cleanup, render } from '@testing-library/react'
import type { SnapshotRow } from '../api/types'

// An unchanged snapshot that a threshold or a mask hid says which on its tile (sc-10932).
vi.mock('@tanstack/react-router', () => ({
  Link: ({ children, className }: { children: React.ReactNode; className?: string }) => (
    <a className={className}>{children}</a>
  ),
}))

const { ThumbGrid } = await import('../components/Thumbs')

const row = (name: string, hidden: SnapshotRow['hidden']) =>
  ({ id: name, name, kind: 'image', state: 'unchanged', hidden, thumbnail_url: null }) as unknown as SnapshotRow

describe('the thumbnail grid', () => {
  afterEach(cleanup)
  it('says what hid a snapshot, and nothing for one that is the same', () => {
    const list = [row('a', 'within_threshold'), row('b', 'masked'), row('c', null)]
    const { container } = render(<ThumbGrid list={list} org="o" project="p" number={1} onExpired={() => {}} />)
    const tiles = [...container.querySelectorAll('.thumb-tile')].map((t) => t.textContent)
    expect(tiles).toEqual(['awithin threshold', 'bmasked', 'c'])
  })
})
