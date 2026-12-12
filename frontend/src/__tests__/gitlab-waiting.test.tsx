import { afterEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { post } from '../api/client'

vi.mock('../api/client', async (actual) => ({ ...(await actual<object>()), post: vi.fn() }))
const navigate = vi.fn()
vi.mock('@tanstack/react-router', () => ({ useNavigate: () => navigate }))
const { GitlabWaiting } = await import('../components/GitlabWaiting')
const mockPost = vi.mocked(post)
const CHECK = '/api/ui/orgs/orbit/projects/rover/gitlab-check'

function view(props: { bot?: string; lead?: string } = {}) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  return render(
    <QueryClientProvider client={client}>
      <GitlabWaiting org="orbit" project="rover" url="https://gitlab.com/orbit/rover" {...props} />
    </QueryClientProvider>,
  )
}

afterEach(() => {
  cleanup()
  vi.clearAllMocks()
})

describe('a GitLab project waiting for the bot (sc-11968)', () => {
  it('says whom to invite where, and links to the project members page', () => {
    view()
    expect(screen.getByRole('heading', { name: 'Invite @visualci to orbit/rover' })).toBeTruthy()
    const invite = screen.getByRole('link', { name: 'Invite @visualci on GitLab' })
    expect(invite.getAttribute('href')).toBe('https://gitlab.com/orbit/rover/-/project_members')
  })

  it('checks again when the tab comes back, not when the page opens', async () => {
    mockPost.mockResolvedValue({ state: 'waiting', project: 'rover', url: 'https://gitlab.com/orbit/rover' })
    view()
    act(() => void window.dispatchEvent(new Event('focus')))
    expect(mockPost).not.toHaveBeenCalled()
    act(() => {
      window.dispatchEvent(new Event('blur'))
      window.dispatchEvent(new Event('focus'))
    })
    await waitFor(() => expect(mockPost).toHaveBeenCalledWith(CHECK))
    expect(await screen.findByText('@visualci isn’t on the project yet.')).toBeTruthy()
    expect(navigate).not.toHaveBeenCalled()
  })

  it('opens the linked project’s settings, and shows a refusal in the reader’s words', async () => {
    mockPost.mockRejectedValueOnce(new Error('You need Maintainer access to add it'))
    view()
    fireEvent.click(screen.getByRole('button', { name: 'Check again' }))
    expect((await screen.findByRole('alert')).textContent).toBe('You need Maintainer access to add it')
    mockPost.mockResolvedValueOnce({ state: 'linked', project: 'rover', url: 'https://gitlab.com/orbit/rover' })
    fireEvent.click(screen.getByRole('button', { name: 'Check again' }))
    await waitFor(() =>
      expect(navigate).toHaveBeenCalledWith({ to: '/$org/$project', params: { org: 'orbit', project: 'rover' }, search: { tab: 'settings' } }),
    )
  })

  it('names a self-managed GitLab’s bot, and says why when a sync lost the link (sc-11971)', () => {
    const lead = 'VisualCI’s bot can’t reach orbit/rover any more. Invite @ci-bot to it as a Developer.'
    view({ bot: 'ci-bot', lead })
    expect(screen.getByRole('heading', { name: 'Invite @ci-bot to orbit/rover' })).toBeTruthy()
    expect(screen.getByRole('link', { name: 'Invite @ci-bot on GitLab' })).toBeTruthy()
    expect(screen.getByRole('status').textContent).toBe(lead)
  })
})
