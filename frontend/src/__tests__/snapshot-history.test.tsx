import { afterEach, describe, expect, it, vi } from 'vitest'
import { cleanup, render, screen, within } from '@testing-library/react'
import type { ReactNode } from 'react'
import type { HistoryStep, SnapshotHistory } from '../api/history'

vi.mock('@tanstack/react-router', () => ({
  Link: ({ children, className }: { children: ReactNode; className?: string }) => (
    <a href="#" className={className}>
      {children}
    </a>
  ),
  getRouteApi: () => ({ useParams: () => ({}) }),
}))
const { History } = await import('../pages/HistoryPage')

afterEach(cleanup)

const step = (build: number, over: Partial<HistoryStep> = {}): HistoryStep => ({
  build,
  snapshot: `s${build}`,
  branch: 'main',
  pr_number: null,
  commit: 'abcdef1234',
  created_at: '2026-12-10T10:00:00Z',
  state: 'changed',
  review: 'approved',
  build_review: 'approved',
  decided: { kind: 'automatic' },
  image: { url: `https://blobs.test/${build}.png`, color: '#ffffff', width: 1440, height: 900 },
  ...over,
})

function view(steps: HistoryStep[], more = false, kind = 'image') {
  const history: SnapshotHistory = {
    build_number: 7,
    snapshot: { id: 's7', name: 'signup/1440-light', platform: '', kind },
    steps,
    more,
  }
  return render(<History org="acme" project="web" number={7} id="s7" history={history} onExpired={() => {}} />)
}

const row = (build: number) => screen.getByText(`Build #${build}`).closest('li')!

// sc-12364: each build that changed the snapshot, who decided it, and its image then.
describe('a snapshot history', () => {
  it('says who approved or rejected each step, and how an approval came without a review', () => {
    view([
      step(7, { review: null, build_review: 'pending', decided: null, branch: 'fix-footer', pr_number: 41 }),
      step(2, { review: null, build_review: 'superseded', decided: null }),
      step(6, { review: 'rejected', decided: { kind: 'review', action: 'reject', by: "Ada's agent" } }),
      step(5, { decided: { kind: 'review', action: 'approve', by: 'Grace' } }),
      step(4, { decided: { kind: 'carried' } }),
      step(3, { decided: { kind: 'inherited', build: 2 } }),
      step(8, { review: 'rejected', decided: { kind: 'rejection_carried', build: 2 } }),
      step(1, { state: 'added' }),
    ])
    const facts = (b: number) => within(row(b)).getAllByRole('definition').map((d) => d.textContent)
    expect(facts(7)).toContain('needs review')
    expect(facts(2)).toContain('superseded')
    expect(within(row(7)).getByText('this build')).toBeTruthy()
    expect(within(row(7)).getByText('#41')).toBeTruthy()
    expect(within(row(6)).getByText('Rejected by')).toBeTruthy()
    expect(facts(6)).toContain("Ada's agent")
    expect(within(row(5)).getByText('Approved by')).toBeTruthy()
    expect(facts(5)).toContain('Grace')
    expect(facts(4)[1]).toMatch(/^Carried over/)
    expect(facts(3)[1]).toMatch(/^On build #2/)
    expect(within(row(8)).getByText('Rejected')).toBeTruthy()
    expect(facts(8)[1]).toMatch(/^On build #2/)
    expect(facts(1)[1]).toMatch(/^Automatically/)
  })

  it("shows each step's image, or says it was deleted", () => {
    const { container } = view([step(2), step(1, { image: null })])
    expect(container.querySelectorAll('.history-shot img')).toHaveLength(1)
    expect(within(row(1)).getByText(/Image deleted/)).toBeTruthy()
  })

  it('shows a text snapshot without images', () => {
    const { container } = view([step(1, { image: null })], false, 'text')
    expect(container.querySelector('.history-image')).toBeNull()
  })

  it('says so when nothing has changed it yet', () => {
    view([])
    expect(screen.getByText('No changes yet')).toBeTruthy()
  })

  it('says when older builds are left out', () => {
    view([step(2), step(1)], true)
    expect(screen.getByText('Only the newest 2 builds are listed.')).toBeTruthy()
  })
})
