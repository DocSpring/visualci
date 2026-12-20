import { afterEach, describe, expect, it, vi } from 'vitest'
import { trackCreateFormOpened } from '../lib/track'

describe('trackCreateFormOpened', () => {
  afterEach(() => {
    delete (window as { plausible?: unknown }).plausible
  })

  it('sends one event with where the form was opened from', () => {
    const plausible = vi.fn()
    ;(window as { plausible?: unknown }).plausible = plausible
    trackCreateFormOpened('settings')
    expect(plausible).toHaveBeenCalledExactlyOnceWith('Create form opened', { props: { source: 'settings' } })
  })

  it('does nothing where Plausible is not loaded', () => {
    expect(() => trackCreateFormOpened('checklist')).not.toThrow()
  })
})
