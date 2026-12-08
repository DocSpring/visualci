import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { del, get } from '../api/client'
import { PageExceptions } from '../components/PageExceptions'
import type { PageExceptions as Data } from '../api/pageExceptions'

vi.mock('../api/client', async (actual) => ({ ...(await actual<object>()), get: vi.fn(), del: vi.fn() }))
const mockGet = vi.mocked(get)
const mockDel = vi.mocked(del)

const BASE = '/api/ui/orgs/acme/projects/web/page-exceptions'
const data: Data = {
  variants: [
    { id: 4, name: 'web/home', platform: 'chrome-linux', page: 1, image_url: 'https://blobs.test/v.png', added_by: 'Ada',
      added_at: '2026-12-08T09:00:00Z' },
  ],
  ignored: [
    { id: 7, name: 'receipt.pdf', platform: '', fingerprint: 'f1', added_by: null, added_at: '2026-12-08T10:00:00Z' },
  ],
}

function view(canRemove = true) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  return render(
    <QueryClientProvider client={client}>
      <PageExceptions org="acme" project="web" canRemove={canRemove} />
    </QueryClientProvider>,
  )
}

// The project's settings list what the snapshot page's "Also accept this" and "Always ignore this diff" left in place,
// newest first, each with Remove: the undo (sc-11441).
describe('the page exceptions list', () => {
  beforeEach(() => {
    mockGet.mockReset()
    mockDel.mockReset()
  })
  afterEach(cleanup)

  it('lists both kinds, newest first, and Remove undoes one', async () => {
    mockGet.mockResolvedValue(data)
    mockDel.mockResolvedValue({ removed: 7 })
    view()
    await screen.findByText('Also accepted and ignored')
    const rows = screen.getAllByRole('row').slice(1)
    // The first cell carries the kind too, for a phone, where the Kind column is hidden.
    expect(rows.map((r) => r.querySelector('td')?.textContent)).toEqual([
      'receipt.pdfAlways ignored',
      'web/homechrome-linuxAlso accepted',
    ])
    expect(rows.map((r) => r.querySelectorAll('td')[1].textContent)).toEqual(['Always ignored', 'Also accepted'])
    // The explanation is in the heading's (?), not a paragraph under it.
    expect(screen.getByRole('button', { name: 'About also accepted and ignored' })).toBeTruthy()
    expect(screen.queryByText(/Remove one to review/)).toBeNull()
    fireEvent.click(screen.getAllByRole('button', { name: 'Remove' })[0])
    await waitFor(() => expect(mockDel).toHaveBeenCalledWith(`${BASE}/ignore/7`))
  })

  it("shows nothing when there's nothing to undo", async () => {
    mockGet.mockResolvedValue({ variants: [], ignored: [] })
    const { container } = view()
    await waitFor(() => expect(mockGet).toHaveBeenCalledWith(BASE))
    expect(container.textContent).toBe('')
  })

  it('has no Remove for a read-only member', async () => {
    mockGet.mockResolvedValue(data)
    view(false)
    await screen.findByText('Also accepted and ignored')
    expect(screen.queryByRole('button', { name: 'Remove' })).toBeNull()
  })
})
