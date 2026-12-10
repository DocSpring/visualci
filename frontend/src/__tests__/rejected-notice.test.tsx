import { afterEach, beforeAll, describe, expect, it } from 'vitest'
import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { RejectedNotice } from '../components/RejectedNotice'

// A rejected build says how to clear it: a label and the way out, with the whole explanation in its (?) (sc-10003).
describe('the rejected notice', () => {
  // jsdom has no ResizeObserver, which the open tooltip's positioning uses.
  beforeAll(() => {
    globalThis.ResizeObserver ??= class {
      observe() {}
      unobserve() {}
      disconnect() {}
    } as unknown as typeof ResizeObserver
  })
  afterEach(cleanup)
  const full =
    "Build #7 rejected these changes, and this build didn't send this suite's snapshots again, so it carries the rejection."
  it('names the rejection, where it came from, and the way out', () => {
    const rejected = {
      short: 'Rejected in build #7: push a fix, or re-run the capture if it was flaky',
      full,
      flaky: false,
      from_build: 7,
    }
    const { container } = render(<RejectedNotice rejected={rejected} />)
    expect(container.querySelector('strong')?.textContent).toBe('Rejected in build #7:')
    expect(container.querySelector('span')?.textContent).toBe('push a fix, or re-run the capture if it was flaky ')
    fireEvent.click(screen.getByRole('button', { name: 'How do I clear it?' }))
    expect(screen.getByText(full)).toBeTruthy()
  })
})
