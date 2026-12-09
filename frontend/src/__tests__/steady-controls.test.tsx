import { afterEach, describe, expect, it } from 'vitest'
import { act, cleanup, fireEvent, render, renderHook } from '@testing-library/react'
import { Button, SteadyLabel } from '../components/ui'
import { ReviewNoteButton, ReviewNoteField, useReviewNote } from '../components/ReviewNote'

// Review controls hold their places when their state changes (sc-11140): nothing is added to or taken from a row, and a
// button's contents don't change its width.
describe('controls that hold their place', () => {
  afterEach(cleanup)

  it('loading: the spinner covers the label, which stays (and keeps the name)', () => {
    const { getByRole, rerender } = render(<Button>Reject</Button>)
    const button = getByRole('button')
    const label = button.querySelector('.btn-label')
    expect(label?.textContent).toBe('Reject')
    rerender(<Button loading>Reject</Button>)
    expect(button.querySelector('.btn-label')).toBe(label)
    expect(label?.textContent).toBe('Reject')
    expect(button.querySelector('.btn-label + .spinner')).not.toBeNull()
    expect(button.getAttribute('data-loading')).toBe('true')
  })

  it('a steady label holds a place for its widest text, unseen', () => {
    const { container } = render(<SteadyLabel text="Preparing… 4%" reserve={['Download images', 'Preparing… 100%']} />)
    const sizers = [...container.querySelectorAll('.steady-sizer')]
    expect(sizers.map((s) => s.textContent)).toEqual(['Download images', 'Preparing… 100%'])
    expect(sizers.every((s) => s.getAttribute('aria-hidden') === 'true')).toBe(true)
    expect(container.querySelector('.steady-label > :last-child')?.textContent).toBe('Preparing… 4%')
  })

  it('"Add note" stays where it is while the note is open, and takes you to the field', () => {
    const { result } = renderHook(() => useReviewNote())
    const view = () => (
      <>
        <ReviewNoteButton note={result.current} />
        <ReviewNoteField note={result.current} />
      </>
    )
    const { getByRole, getByLabelText, rerender } = render(view())
    const button = getByRole('button', { name: 'Add note' })
    expect(button.getAttribute('aria-expanded')).toBe('false')
    act(() => fireEvent.click(button))
    rerender(view())
    expect(getByRole('button', { name: 'Add note' })).toBe(button)
    expect(button.getAttribute('aria-expanded')).toBe('true')
    const field = getByLabelText('Why (optional)')
    button.focus()
    act(() => fireEvent.click(button))
    expect(document.activeElement).toBe(field)
  })
})
