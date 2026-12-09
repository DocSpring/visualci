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
    fireEvent.click(screen.getByRole('button', { name: 'Also accept this version' }))
    fireEvent.click(screen.getByRole('button', { name: 'Always ignore changes in these areas' }))
    expect(onAction.mock.calls).toEqual([['variant'], ['ignore']])
  })

  it('explains both in one (?) that a tap opens', () => {
    render(<PageActions busy={() => false} onAction={() => {}} />)
    expect(screen.queryByRole('tooltip')).toBeNull()
    const help = screen.getByRole('button', { name: 'What do these do?' })
    fireEvent.pointerDown(help, { pointerType: 'touch' })
    fireEvent.click(help)
    expect(screen.getByRole('tooltip').textContent).toBe(
      'Also accept this version: Builds that render this page exactly like this also pass. The approved baseline ' +
        'stays.' +
        'Always ignore changes in these areas: Later builds that change exactly these areas of this snapshot, and ' +
        'nothing else, pass without review, even if what changed there is a real bug. Use it only for content that ' +
        'changes on every run, such as a timestamp. Undo it in Settings → Ignored changes.',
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
    expect(screen.getByRole('button', { name: /Always ignore changes in these areas/ }).hasAttribute('disabled')).toBe(true)
    expect(screen.getByRole('button', { name: 'Also accept this version' }).hasAttribute('disabled')).toBe(false)
  })
})
