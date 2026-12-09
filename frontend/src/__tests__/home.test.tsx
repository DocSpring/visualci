import { afterEach, describe, expect, it, vi } from 'vitest'
import { cleanup, render } from '@testing-library/react'

// `/` signed out: the landing page on the site's host or a single-origin server, never on the app's own host, which
// goes to the site instead (3 Dec 2026: "Sign out" showed the landing page at app.visualci.com).
const hosts = vi.hoisted(() => ({ app: false, left: [] as string[] }))
vi.mock('../lib/hosts', () => ({
  onAppHost: () => hosts.app,
  siteUrl: (path = '/') => `https://visualci.com${path}`,
  leaveFor: (url: string) => hosts.left.push(url),
}))
vi.mock('@tanstack/react-router', () => ({
  Navigate: () => null,
  getRouteApi: () => ({ useSearch: () => ({}) }),
}))
vi.mock('../api/hooks', () => ({ useMe: () => ({ isPending: false, data: null }) }))
vi.mock('../pages/Landing', () => ({ Landing: () => <main data-testid="landing" /> }))
vi.mock('../components/AppShell', () => ({ AppShell: () => null }))
vi.mock('../pages/OrgsPage', () => ({ OrgsPage: () => null }))

const { Home } = await import('../pages/Home')

describe('the front page, signed out', () => {
  afterEach(cleanup)
  it('is the landing page off the app host', async () => {
    hosts.app = false
    hosts.left = []
    const { findByTestId } = render(<Home />)
    // Loaded when it's shown, so the app's pages don't load it
    expect(await findByTestId('landing')).not.toBeNull()
    expect(hosts.left).toEqual([])
  })
  it('never renders the landing page on the app host, and goes to the site', () => {
    hosts.app = true
    hosts.left = []
    const { queryByTestId } = render(<Home />)
    expect(queryByTestId('landing')).toBeNull()
    expect(hosts.left).toEqual(['https://visualci.com/'])
  })
})
