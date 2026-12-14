import { afterEach, beforeAll, describe, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { PageActions } from '../components/PageActions'
import { pageActionable } from '../lib/review'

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
        'Always ignore changes in these areas: Later changes in exactly these areas pass without review, even real ' +
        'bugs. Use only for content that changes every run, like a timestamp.',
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

// `visualci review` serves every build as `local`, and its server writes the variant, so its changed pages offer the
// actions too: the hosted app's CI-only rule hid "Also accept this version" there.
describe('which changed pages offer the actions', () => {
  const changed = { op: 'changed', state: 'changed' }
  it('a CI build on the hosted app, never one sent from a laptop', () => {
    expect(pageActionable(changed, 'ci', 'hosted')).toBe(true)
    expect(pageActionable(changed, 'local', 'hosted')).toBe(false)
  })
  it("visualci review's builds, never the read-only report's", () => {
    expect(pageActionable(changed, 'local', 'review')).toBe(true)
    expect(pageActionable(changed, 'local', 'report')).toBe(false)
  })
  it('only a page that changed', () => {
    expect(pageActionable({ op: 'unchanged', state: 'unchanged' }, 'ci', 'hosted')).toBe(false)
    expect(pageActionable({ op: 'changed', state: 'tolerated' }, 'local', 'review')).toBe(false)
  })
})
