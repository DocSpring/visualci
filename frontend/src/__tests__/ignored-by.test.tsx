import { afterEach, describe, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { del, post } from '../api/client'
import type { IgnoredBy as IgnoredByData } from '../api/pageExceptions'
import { Toaster } from '../components/Toast'

vi.mock('../api/client', async (actual) => ({ ...(await actual<object>()), del: vi.fn(), post: vi.fn() }))
vi.mock('@tanstack/react-router', () => ({ useParams: () => ({ org: 'acme', project: 'web' }) }))
const { IgnoredBy } = await import('../components/IgnoredBy')
const mockDel = vi.mocked(del)
const mockPost = vi.mocked(post)

const by: IgnoredByData = { id: 7, added_by: 'Ada', added_agent: null, added_at: '2026-12-08T10:00:00Z' }
const view = (canRemove: boolean, who = by) =>
  render(
    <QueryClientProvider client={new QueryClient()}>
      <span className="line">
        <IgnoredBy by={who} canRemove={canRemove} />
      </span>
      <Toaster />
    </QueryClientProvider>,
  )

// An ignored page says who ignored it and when, with Remove where it is (Nathan, 9 Dec 2026).
describe('an ignored page', () => {
  afterEach(cleanup)

  it('names who ignored it; Remove undoes it for later builds, and the toast\'s Undo puts it back', async () => {
    mockDel.mockResolvedValue({ removed: 7, undo: 'sealed-7' })
    mockPost.mockResolvedValue({ restored: 7 })
    const { container } = view(true)
    const line = () => container.querySelector('.line')!.textContent
    expect(line()).toMatch(/^Added by Ada, \S.*\SRemove$/)
    fireEvent.click(screen.getByRole('button', { name: 'Remove' }))
    await waitFor(() => expect(mockDel).toHaveBeenCalledWith('/api/ui/orgs/acme/projects/web/page-exceptions/ignore/7'))
    expect((await screen.findByRole('status')).textContent).toContain('Removed. Later builds review changes here again.')
    await waitFor(() => expect(line()).toBe(''))
    fireEvent.click(screen.getByRole('button', { name: 'Undo' }))
    await waitFor(() =>
      expect(mockPost).toHaveBeenCalledWith('/api/ui/orgs/acme/projects/web/page-exceptions/ignore/restore', { undo: 'sealed-7' }),
    )
    await waitFor(() => expect(line()).toMatch(/^Added by Ada, /))
  })

  it('names the agent for its person, and has no Remove for someone who can\'t review', () => {
    const { container } = view(false, { ...by, added_agent: 'visualci ci' })
    expect(container.querySelector('.line')!.textContent).toMatch(/^Added by visualci ci for Ada, \S.*\S$/)
    expect(screen.queryByRole('button', { name: 'Remove' })).toBeNull()
  })
})
