import type { AnchorHTMLAttributes, ReactNode } from 'react'
import { describe, expect, it, vi } from 'vitest'
import { render } from '@testing-library/react'

vi.mock('@tanstack/react-router', () => ({
  Link: ({ children, className }: AnchorHTMLAttributes<HTMLAnchorElement> & { children: ReactNode }) => (
    <a className={className} href="#">
      {children}
    </a>
  ),
}))
vi.mock('../api/hooks', () => ({
  useStaffSignups: () => ({
    data: {
      signups: [],
      waitlist: {
        total: 3,
        signed_up_since: 1,
        entries: [
          { login: 'ola', name: null, email: null, source: 'web', created_at: '2026-12-01T10:00:00Z', signed_up: false, signed_up_at: null },
          { login: 'kim-gh', name: 'Kim', email: 'kim@example.test', source: 'mcp: Cursor', created_at: '2026-11-30T10:00:00Z', signed_up: true, signed_up_at: '2026-12-02T09:00:00Z' },
        ],
      },
    },
  }),
}))

const { StaffPage } = await import('../pages/StaffPage')

describe('the staff page', () => {
  it('shows the waitlist with its counts and who has signed up since', () => {
    const { container } = render(<StaffPage />)
    const section = Array.from(container.querySelectorAll('section')).find((s) => s.querySelector('h2')?.textContent === 'Waitlist')
    expect(section).toBeDefined()
    expect(section?.querySelector('.stat-counts')?.textContent).toBe('3 on the waitlist1 signed up since')
    const rows = Array.from(section?.querySelectorAll('tbody tr') ?? []).map((r) => Array.from(r.querySelectorAll('td')).map((td) => td.textContent?.trim()))
    expect(rows.map((r) => r.slice(0, 3))).toEqual([
      ['@ola', '—', 'web'],
      ['Kim @kim-gh', 'kim@example.test', 'mcp: Cursor'],
    ])
    expect(rows[0][3]).toBe('Waiting')
    expect(rows[1][3]).not.toBe('Waiting')
  })
})
