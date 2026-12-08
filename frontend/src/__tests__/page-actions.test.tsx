import { afterEach, beforeAll, describe, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { PageActions } from '../components/PageActions'

// A changed page's two actions for flaky cases say what they do, and one (?) beside them explains both, opening with a
// tap so phones get it (sc-11296).
describe('the page actions', () => {
  beforeAll(() => {
    // jsdom has no ResizeObserver, which the open tooltip's positioning uses.
    globalThis.ResizeObserver ??= class {
      observe() {}
      unobserve() {}
      disconnect() {}
    } as unknown as typeof ResizeObserver
  })
  afterEach(cleanup)

  it('names each button for what it does, and sends its action', () => {
    const onAction = vi.fn()
    render(<PageActions busy={() => false} onAction={onAction} />)
    fireEvent.click(screen.getByRole('button', { name: 'Also accept this' }))
    fireEvent.click(screen.getByRole('button', { name: 'Always ignore this diff' }))
    expect(onAction.mock.calls).toEqual([['variant'], ['ignore']])
  })

  it('explains both in one (?) that a tap opens', () => {
    render(<PageActions busy={() => false} onAction={() => {}} />)
    expect(screen.queryByRole('tooltip')).toBeNull()
    const help = screen.getByRole('button', { name: 'What do these do?' })
    fireEvent.pointerDown(help, { pointerType: 'touch' })
    fireEvent.click(help)
    expect(screen.getByRole('tooltip').textContent).toBe(
      'Also accept this: builds that draw the page like this pass too. The baseline stays.' +
        'Always ignore this diff: this exact difference never needs review again.' +
        "Undo either in the project's settings.",
    )
  })

  it('opens below the (?), off the page name and view tabs, and Esc closes it', () => {
    render(<PageActions busy={() => false} onAction={() => {}} />)
    const help = screen.getByRole('button', { name: 'What do these do?' })
    fireEvent.pointerDown(help, { pointerType: 'touch' })
    fireEvent.click(help)
    expect(document.querySelector('.tip')?.getAttribute('data-side')).toBe('bottom')
    fireEvent.keyDown(document.activeElement ?? document.body, { key: 'Escape' })
    expect(screen.queryByRole('tooltip')).toBeNull()
  })

  it('shows which action is working', () => {
    render(<PageActions busy={(a) => a === 'ignore'} onAction={() => {}} />)
    expect(screen.getByRole('button', { name: /Always ignore this diff/ }).hasAttribute('disabled')).toBe(true)
    expect(screen.getByRole('button', { name: 'Also accept this' }).hasAttribute('disabled')).toBe(false)
  })
})
