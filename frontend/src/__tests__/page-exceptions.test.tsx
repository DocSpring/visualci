import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import type { ReactNode } from 'react'
import { del, get, post } from '../api/client'
import type { PageExceptions as Data } from '../api/pageExceptions'
import { Toaster } from '../components/Toast'

vi.mock('../api/client', async (actual) => ({ ...(await actual<object>()), get: vi.fn(), del: vi.fn(), post: vi.fn() }))
// A row's name links to the page it was made on: the link's address is what's checked here.
vi.mock('@tanstack/react-router', () => ({
  Link: ({ params, children, className }: { params: Record<string, string | number>; children: ReactNode; className?: string }) => (
    <a className={className} href={`/${params.org}/${params.project}/builds/${params.number}/snapshots/${params.id}`}>
      {children}
    </a>
  ),
}))
const { PageExceptions } = await import('../components/PageExceptions')
const mockGet = vi.mocked(get)
const mockDel = vi.mocked(del)
const mockPost = vi.mocked(post)

const BASE = '/api/ui/orgs/acme/projects/web/page-exceptions'
const data: Data = {
  variants: [
    { id: 4, name: 'web/home', platform: 'chrome-linux', page: 1, document: false, image_url: 'https://blobs.test/v.png',
      made_on: { build: 42, snapshot: 'snap-1' }, added_by: 'Ada', added_at: '2026-12-08T09:00:00Z' },
  ],
  ignored: [
    { id: 7, name: 'receipt.pdf', platform: '', page: 2, document: null, fingerprint: 'f1', image_url: 'https://blobs.test/r.png',
      image_size: [800, 1000], regions: [{ x: 600, y: 40, width: 120, height: 20 }], made_on: null, added_by: null,
      added_at: '2026-12-08T10:00:00Z' },
  ],
}

function view(canRemove = true) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  return render(
    <QueryClientProvider client={client}>
      <PageExceptions org="acme" project="web" canRemove={canRemove} />
      <Toaster />
    </QueryClientProvider>,
  )
}

// The project's settings list what the snapshot page's "Also accept this version" and "Always ignore changes in these
// areas" left in place, in two lists, newest first, each with Remove: the undo (sc-11441).
describe('the page exceptions list', () => {
  // jsdom has no modal dialogs.
  const showModal = vi.fn()
  beforeEach(() => {
    HTMLDialogElement.prototype.showModal = showModal
    showModal.mockReset()
    mockGet.mockReset()
    mockDel.mockReset()
    mockPost.mockReset()
  })
  afterEach(cleanup)

  it('lists each kind under its own heading, and Remove undoes one', async () => {
    mockGet.mockResolvedValue(data)
    mockDel.mockResolvedValue({ removed: 7, undo: 'sealed-7' })
    mockPost.mockResolvedValue({ restored: 7 })
    view()
    const accepted = (await screen.findByRole('heading', { name: /Also accepted versions/ })).closest('section')!
    const ignored = screen.getByRole('heading', { name: /Ignored changes/ }).closest('section')!
    const firstCells = (s: Element) => Array.from(s.querySelectorAll('tbody tr')).map((r) => r.querySelector('.page-exception-label')?.textContent)
    expect(firstCells(accepted)).toEqual(['web/homechrome-linux'])
    expect(firstCells(ignored)).toEqual(['receipt.pdfpage 2'])
    // An ignored change's preview is its page cropped to its areas, each boxed; it opens the whole page, boxed too.
    const preview = within(ignored as HTMLElement).getByRole('button', { name: 'Show receipt.pdf, page 2' })
    const crop = preview.querySelector('svg.boxed-page')!
    expect(crop.querySelectorAll('rect')).toHaveLength(1)
    expect(crop.getAttribute('viewBox')).toBe('540 0 240 180')
    fireEvent.click(preview)
    expect(showModal).toHaveBeenCalledOnce()
    const whole = ignored.querySelector('dialog[aria-label="receipt.pdf, page 2"] svg.boxed-page')!
    expect(whole.getAttribute('viewBox')).toBe('0 0 800 1000')
    expect(whole.querySelectorAll('rect')).toHaveLength(1)
    // An also accepted version's preview is its page, and opens it.
    expect(within(accepted as HTMLElement).getByRole('button', { name: 'Show web/home' }).querySelector('img')).not.toBeNull()
    // Each list explains itself in its heading's (?), not a paragraph under it.
    expect(screen.getByRole('button', { name: 'About also accepted versions' })).toBeTruthy()
    expect(screen.getByRole('button', { name: 'About ignored changes' })).toBeTruthy()
    expect(screen.queryByText(/Remove one to review/)).toBeNull()
    // A row made since its build was recorded links to that page; one from before is plain text (sc-11457).
    expect(within(accepted as HTMLElement).getByRole('link', { name: 'web/home' }).getAttribute('href')).toBe(
      '/acme/web/builds/42/snapshots/snap-1',
    )
    expect(within(ignored as HTMLElement).queryByRole('link')).toBeNull()
    // Remove, then the toast's Undo puts it back.
    fireEvent.click(within(ignored as HTMLElement).getByRole('button', { name: 'Remove' }))
    await waitFor(() => expect(mockDel).toHaveBeenCalledWith(`${BASE}/ignore/7`))
    expect((await screen.findByRole('status')).textContent).toContain('Removed. Later builds review changes here again.')
    fireEvent.click(screen.getByRole('button', { name: 'Undo' }))
    await waitFor(() => expect(mockPost).toHaveBeenCalledWith(`${BASE}/ignore/restore`, { undo: 'sealed-7' }))
  })

  // A PDF's page 1 is named too: "receipt.pdf" alone reads as the whole file ignored (11 Dec 2026). An image has one
  // page, so it gets none; a row whose snapshot is gone names a page past the first, where it's still clearly a PDF's.
  it("names a PDF's page, page 1 too, and no page for an image", async () => {
    const row = data.ignored[0]
    mockGet.mockResolvedValue({
      variants: [],
      ignored: [
        { ...row, id: 8, page: 1, document: true },
        { ...row, id: 9, name: 'web/home', page: 1, document: false },
        { ...row, id: 10, name: 'old.pdf', page: 1, document: null },
      ],
    })
    view()
    const ignored = (await screen.findByRole('heading', { name: /Ignored changes/ })).closest('section')!
    const labels = Array.from(ignored.querySelectorAll('tbody tr')).map((r) => r.querySelector('.page-exception-label')?.textContent)
    expect(labels).toEqual(['receipt.pdfpage 1', 'web/home', 'old.pdf'])
    expect(within(ignored as HTMLElement).getByRole('button', { name: 'Show receipt.pdf, page 1' })).toBeTruthy()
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
    await screen.findByRole('heading', { name: /Ignored changes/ })
    expect(screen.queryByRole('button', { name: 'Remove' })).toBeNull()
  })
})
