import { fireEvent, render, screen } from '@testing-library/react'
import { beforeAll, describe, expect, it } from 'vitest'
import { ApprovalSettings } from '../components/ApprovalSettings'

describe('ApprovalSettings', () => {
  beforeAll(() => {
    // jsdom has no ResizeObserver, which the open tooltip's positioning uses.
    globalThis.ResizeObserver ??= class {
      observe() {}
      unobserve() {}
      disconnect() {}
    } as unknown as typeof ResizeObserver
  })

  const view = () =>
    render(
      <ApprovalSettings mode="except" cantApprove="" approvers="" tokensCanApprove={false} canEdit onChange={() => {}} />,
    )

  it('explains who can approve in a (?) and links the docs from the heading row', () => {
    view()
    expect(screen.queryByText(/Approving, rejecting, accepting a variant/)).toBeNull()
    const help = screen.getByRole('button', { name: 'About who can approve' })
    fireEvent.pointerDown(help, { pointerType: 'touch' })
    fireEvent.click(help)
    expect(screen.getByRole('tooltip').textContent).toMatch(/^Approving, rejecting, accepting a variant and ignoring a change\./)
    const link = screen.getByRole('link', { name: 'Roles and permissions' })
    expect(link.closest('legend')).not.toBeNull()
  })
})
