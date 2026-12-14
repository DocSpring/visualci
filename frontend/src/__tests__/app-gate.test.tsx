import { describe, expect, it, vi } from 'vitest'
import { fireEvent, render } from '@testing-library/react'
import { ApiError } from '../api/client'

const refetch = vi.fn()

vi.mock('@tanstack/react-router', () => ({
  Link: () => null,
  Outlet: () => null,
  useLocation: () => ({ pathname: '/acme' }),
  useNavigate: () => vi.fn(),
  useParams: () => ({}),
  useRouterState: () => false,
}))
vi.mock('../api/hooks', () => ({
  useMe: () => ({ isPending: false, isError: true, isFetching: false, error: new ApiError(502, 'Bad gateway', null), refetch }),
  useInvitationAnswer: () => ({}),
  useLogout: () => ({ mutate: vi.fn() }),
  useProject: () => ({}),
  useSnapshot: () => ({}),
}))

const { AppGate } = await import('../components/AppShell')

describe('the app when the server is unreachable', () => {
  it('says so in the sign-in frame, offers to try again, and keeps the answer small', () => {
    const page = render(<AppGate />)
    expect(page.getByRole('heading', { name: 'Couldn’t reach VisualCI' })).toBeTruthy()
    fireEvent.click(page.getByRole('button', { name: 'Try again' }))
    expect(refetch).toHaveBeenCalledOnce()
    expect(page.container.querySelector('.gate-detail')?.textContent).toBe('Bad gateway')
  })
})
