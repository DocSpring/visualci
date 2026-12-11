// The organization's two quotas, named for the projects that draw on each (Nathan, 10 Dec 2026: the open source pool
// was a sub-line under the plan, and confused a customer, our agents and him).
import { afterEach, describe, expect, it, vi } from 'vitest'
import type { ReactNode } from 'react'
import { cleanup, render, screen } from '@testing-library/react'
import type { Usage } from '../api/usage-types'

vi.mock('@tanstack/react-router', () => ({
  Link: ({ children, className }: { children: ReactNode; className?: string }) => (
    <a href="#" className={className}>
      {children}
    </a>
  ),
}))
vi.mock('../components/Tooltip', () => ({ Tooltip: ({ children }: { children: ReactNode }) => children }))
const { QuotaCards, QuotaChip } = await import('../components/Quotas')

function usage(over: Partial<Usage> & { open?: Partial<Usage['open_source']> }): Usage {
  const { open, ...rest } = over
  return {
    plan: { id: 'free', name: 'Free', price_cents: 0, included_credits: 25_000, credit_packs: false },
    credits_this_month: 3_000,
    included_credits: 25_000,
    pack_credits: 0,
    credit_pack: { credits: 1, price_cents: 1, reload_below: 1 },
    auto_reload_packs: 0,
    reloads_this_month: 0,
    rates: { snapshot_check: 1, text_diff: 1, image_diff: 1, rendered_page: 1 },
    renews_at: null,
    out_of_credits: false,
    open_source: { pool: 1_000_000, used: 12_000, projects: 2, ...open },
    quotas: ['plan', 'open_source'],
    plan_projects: 1,
    summary: '',
    ...rest,
  }
}

afterEach(cleanup)

describe('quotas', () => {
  it('shows only the pool to an organization with only open source projects', () => {
    render(<QuotaChip org="acme" u={usage({ quotas: ['open_source'], plan_projects: 0, credits_this_month: 0 })} />)
    expect(screen.getByText('Open source')).toBeTruthy()
    expect(screen.getByText('12,000 / 1,000,000')).toBeTruthy()
    expect(screen.queryByText(/Free/)).toBeNull()
  })

  it('names each card for the projects that draw on it, side by side', () => {
    render(<QuotaCards u={usage({})} renews="1 Jan" />)
    expect(screen.getByRole('heading', { name: 'Private projects' })).toBeTruthy()
    expect(screen.getByRole('heading', { name: 'Open source projects' })).toBeTruthy()
    expect(screen.getByText('Free plan · 1 project')).toBeTruthy()
    expect(screen.getAllByRole('meter')).toHaveLength(2)
  })

  it('says when the pool is used up that open source builds use the plan', () => {
    render(<QuotaCards u={usage({ open: { used: 1_000_000 } })} renews="1 Jan" />)
    expect(screen.getByText(/The pool is used up until 1 Jan/)).toBeTruthy()
  })

})
