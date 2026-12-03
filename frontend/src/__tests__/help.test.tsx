import { describe, expect, it } from 'vitest'
import { fireEvent, render } from '@testing-library/react'
import { Help } from '../components/ui'

describe('Help', () => {
  it('takes no space while closed and opens on focus, a tap, and closes on Escape', () => {
    const { container, getByRole } = render(<Help>One short sentence.</Help>)
    const tip = container.querySelector('.help-tip')!
    expect(tip.hasAttribute('data-open')).toBe(false)
    const button = getByRole('button', { name: 'What is this?' })
    fireEvent.focus(button)
    expect(tip.hasAttribute('data-open')).toBe(true)
    fireEvent.keyDown(window, { key: 'Escape' })
    expect(tip.hasAttribute('data-open')).toBe(false)
    fireEvent.click(button)
    expect(tip.hasAttribute('data-open')).toBe(true)
    // Screen readers get the sentence either way.
    expect(button.getAttribute('aria-describedby')).toBe(tip.id)
  })
})
