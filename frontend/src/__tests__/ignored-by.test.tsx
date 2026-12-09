import { afterEach, describe, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { del } from '../api/client'
import type { IgnoredBy as IgnoredByData } from '../api/pageExceptions'

vi.mock('../api/client', async (actual) => ({ ...(await actual<object>()), del: vi.fn() }))
vi.mock('@tanstack/react-router', () => ({ useParams: () => ({ org: 'acme', project: 'web' }) }))
const { IgnoredBy } = await import('../components/IgnoredBy')
const mockDel = vi.mocked(del)

const by: IgnoredByData = { id: 7, added_by: 'Ada', added_agent: null, added_at: '2026-12-08T10:00:00Z' }
const view = (canRemove: boolean, who = by) =>
  render(
    <QueryClientProvider client={new QueryClient()}>
      <IgnoredBy by={who} canRemove={canRemove} />
    </QueryClientProvider>,
  )

// An ignored page says who ignored it and when, with Remove where it is (Nathan, 9 Dec 2026).
describe('an ignored page', () => {
  afterEach(cleanup)

  it('names who ignored it, and Remove undoes it for later builds', async () => {
    mockDel.mockResolvedValue({ removed: 7 })
    const { container } = view(true)
    expect(container.textContent).toMatch(/^Added by Ada, \S.*\SRemove$/)
    fireEvent.click(screen.getByRole('button', { name: 'Remove' }))
    await waitFor(() => expect(mockDel).toHaveBeenCalledWith('/api/ui/orgs/acme/projects/web/page-exceptions/ignore/7'))
    expect(await screen.findByText('Removed: later builds review changes here again.')).toBeTruthy()
  })

  it('names the agent for its person, and has no Remove for someone who can\'t review', () => {
    const { container } = view(false, { ...by, added_agent: 'visualci ci' })
    expect(container.textContent).toMatch(/^Added by visualci ci for Ada, \S.*\S$/)
    expect(screen.queryByRole('button', { name: 'Remove' })).toBeNull()
  })
})
