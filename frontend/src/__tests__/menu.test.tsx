import type { AnchorHTMLAttributes, ReactNode } from 'react'
import { describe, expect, it, vi } from 'vitest'
import { fireEvent, render } from '@testing-library/react'

// Links that don't navigate: every item, Billing included, is a click on the page already open.
vi.mock('@tanstack/react-router', () => ({
  Link: ({ children, className }: AnchorHTMLAttributes<HTMLAnchorElement> & { children: ReactNode }) => (
    <a className={className} href="#" onClick={(e) => e.preventDefault()}>
      {children}
    </a>
  ),
  Outlet: () => null,
  useParams: () => ({ org: 'acme' }),
}))
vi.mock('../api/hooks', () => ({
  useMe: () => ({
    data: {
      user: { name: 'Ada', email: 'ada@example.com', login: 'ada', avatar_url: null, identities: [{ forge: 'github' }] },
      organizations: [
        { slug: 'acme', name: 'Acme', role: 'admin' },
        { slug: 'other', name: 'Other', role: 'member' },
      ],
      staff: true,
    },
  }),
  useLogout: () => ({ mutate: vi.fn() }),
  useProject: () => ({}),
  useSnapshot: () => ({}),
}))

const { UserMenu } = await import('../components/AppShell')

describe('the account menu', () => {
  it('closes when any item is clicked', () => {
    const { container } = render(<UserMenu />)
    const menu = container.querySelector('details.menu') as HTMLDetailsElement
    const items = Array.from(container.querySelectorAll('.menu-item'))
    expect(items.map((i) => i.textContent?.trim())).toEqual(
      expect.arrayContaining(['Acme', 'Other', 'All organizations', 'Add a GitHub organization', 'Account and tokens', 'Link another sign-in', 'Billing', 'Settings', 'Sign out']),
    )
    for (const item of items) {
      menu.open = true
      fireEvent.click(item)
      expect(menu.open, `${item.textContent} left the menu open`).toBe(false)
    }
  })
})
