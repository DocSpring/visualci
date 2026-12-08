import { afterEach, describe, expect, it } from 'vitest'
import { act, cleanup, fireEvent, render } from '@testing-library/react'
import { Toaster, toast, toastError } from '../components/Toast'

// A failed action says why in a toast, so the button that started it ("Download images") never moves.
describe('the toast', () => {
  afterEach(cleanup)
  it('shows an error as an error, read out at once, and closes', () => {
    const { container, getByLabelText } = render(<Toaster />)
    act(() => toastError('CSRF token mismatch.'))
    const shown = container.querySelector('.toast')
    expect(shown?.getAttribute('data-tone')).toBe('error')
    expect(shown?.textContent).toBe('CSRF token mismatch.')
    expect(container.querySelector('.toast-region')?.getAttribute('aria-live')).toBe('assertive')
    fireEvent.click(getByLabelText('Dismiss'))
    expect(container.querySelector('.toast')).toBeNull()
  })
  it('keeps a success polite', () => {
    const { container } = render(<Toaster />)
    act(() => toast('Deleted pdfs'))
    expect(container.querySelector('.toast')?.getAttribute('data-tone')).toBe('success')
    expect(container.querySelector('.toast-region')?.getAttribute('aria-live')).toBe('polite')
  })
})
