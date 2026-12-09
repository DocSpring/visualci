import { afterEach, describe, expect, it } from 'vitest'
import { cleanup, render, screen } from '@testing-library/react'
import { SelfHostedNote } from '../pages/BillingPage'

// The billing page's note that payments aren't set up shows only on a server without them (a self-hosted one): the
// screenshots run with payments on, as the hosted service does, so none of them shows it.
describe('the self-hosted note', () => {
  afterEach(cleanup)

  it('shows on a server without payments', () => {
    render(<SelfHostedNote payments={false} />)
    expect(screen.getByText(/Payments aren’t set up on this server/)).toBeTruthy()
  })

  it('stays off hosted billing', () => {
    const { container } = render(<SelfHostedNote payments />)
    expect(container.textContent).toBe('')
  })
})
