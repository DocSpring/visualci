import { afterEach, describe, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render } from '@testing-library/react'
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

  it("shows a thumbnail's average colour until its image loads, and nothing behind it after (sc-10575)", () => {
    const dark = { ...row('dark', null), thumbnail_url: 'https://blobs.test/dark.png', thumbnail_color: '#1e1f22' }
    const unknown = { ...row('new', null), thumbnail_url: 'https://blobs.test/new.png', thumbnail_color: null }
    const { container } = render(<ThumbGrid list={[dark, unknown]} org="o" project="p" number={1} onExpired={() => {}} />)
    const [a, b] = [...container.querySelectorAll<HTMLElement>('.thumb')]
    expect(a.style.backgroundColor).toBe('rgb(30, 31, 34)')
    expect(b.style.backgroundColor).toBe('')
    fireEvent.load(a.querySelector('img')!)
    expect(a.style.backgroundColor).toBe('')
  })
})
