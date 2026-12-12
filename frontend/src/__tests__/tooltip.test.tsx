import type { ReactElement } from 'react'
import { afterEach, beforeAll, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react'
import { Hint, Tooltip, TooltipProvider } from '../components/Tooltip'
import { Help, Pill } from '../components/ui'
import { UNSTABLE, UnstablePill } from '../components/SnapshotHints'

// jsdom has no ResizeObserver, which Radix's positioning uses to follow its anchor.
beforeAll(() => {
  globalThis.ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as unknown as typeof ResizeObserver
})

afterEach(() => {
  cleanup()
  vi.useRealTimers()
})

/** The tooltip element a trigger's aria-describedby names, or null. */
function described(trigger: HTMLElement) {
  const id = trigger.getAttribute('aria-describedby')
  return id ? document.getElementById(id) : null
}

describe('Tooltip', () => {
  it('opens on keyboard focus at once, describes its control, and closes on blur', () => {
    render(
      <Tooltip content="Count this image as correct too.">
        <button type="button">Also accept this version</button>
      </Tooltip>,
    )
    const button = screen.getByRole('button', { name: 'Also accept this version' })
    expect(screen.queryByRole('tooltip')).toBeNull()
    act(() => button.focus())
    const tip = screen.getByRole('tooltip')
    expect(tip.textContent).toBe('Count this image as correct too.')
    expect(described(button)).toBe(tip)
    act(() => button.blur())
    expect(screen.queryByRole('tooltip')).toBeNull()
    expect(button.hasAttribute('aria-describedby')).toBe(false)
  })

  it('opens after the pointer rests on its control, and closes when it leaves', () => {
    vi.useFakeTimers()
    render(
      <Tooltip content="Back to build #3">
        <button type="button">Back</button>
      </Tooltip>,
    )
    const button = screen.getByRole('button', { name: 'Back' })
    fireEvent.pointerMove(button, { pointerType: 'mouse' })
    expect(screen.queryByRole('tooltip')).toBeNull()
    act(() => vi.advanceTimersByTime(500))
    expect(screen.getByRole('tooltip').textContent).toBe('Back to build #3')
    expect(described(button)?.textContent).toBe('Back to build #3')
    // The tooltip stays while the pointer crosses over to it (it can be hovered), and closes once it goes elsewhere.
    fireEvent.pointerLeave(button, { pointerType: 'mouse', clientX: 0, clientY: 0 })
    fireEvent.pointerMove(document, { pointerType: 'mouse', clientX: 900, clientY: 900 })
    expect(screen.queryByRole('tooltip')).toBeNull()
  })

  it('under the shared provider, opens the next tooltip at once once one has opened', () => {
    vi.useFakeTimers()
    render(
      <TooltipProvider>
        <Tooltip content="Reject it">
          <button type="button">Reject</button>
        </Tooltip>
        <Tooltip content="Approve it">
          <button type="button">Approve</button>
        </Tooltip>
      </TooltipProvider>,
    )
    const reject = screen.getByRole('button', { name: 'Reject' })
    const approve = screen.getByRole('button', { name: 'Approve' })
    fireEvent.pointerMove(reject, { pointerType: 'mouse' })
    act(() => vi.advanceTimersByTime(500))
    expect(screen.getByRole('tooltip').textContent).toBe('Reject it')
    fireEvent.pointerLeave(reject, { pointerType: 'mouse', clientX: 0, clientY: 0 })
    fireEvent.pointerMove(document, { pointerType: 'mouse', clientX: 900, clientY: 900 })
    fireEvent.pointerMove(approve, { pointerType: 'mouse' })
    expect(screen.getByRole('tooltip').textContent).toBe('Approve it')
  })

  it('closes on Escape', () => {
    render(
      <Tooltip content="Keyboard shortcuts">
        <button type="button">Keys</button>
      </Tooltip>,
    )
    const button = screen.getByRole('button', { name: 'Keys' })
    act(() => button.focus())
    expect(screen.getByRole('tooltip')).toBeTruthy()
    fireEvent.keyDown(document.activeElement ?? document.body, { key: 'Escape' })
    expect(screen.queryByRole('tooltip')).toBeNull()
  })

  it('renders the bare control when there is nothing to say', () => {
    render(
      <Tooltip content="">
        <button type="button">Plain</button>
      </Tooltip>,
    )
    const button = screen.getByRole('button', { name: 'Plain' })
    act(() => button.focus())
    expect(screen.queryByRole('tooltip')).toBeNull()
    expect(button.hasAttribute('data-state')).toBe(false)
  })
})

describe('Hint', () => {
  it('opens on a tap, so phones get it, and a second tap closes it', () => {
    render(<Hint content="A later build's review covered these changes">superseded</Hint>)
    const trigger = screen.getByRole('button', { name: 'superseded' })
    fireEvent.pointerDown(trigger, { pointerType: 'touch' })
    fireEvent.click(trigger)
    const tip = screen.getByRole('tooltip')
    expect(tip.textContent).toBe("A later build's review covered these changes")
    expect(described(trigger)).toBe(tip)
    // Opening doesn't move focus into the tooltip.
    expect(tip.contains(document.activeElement)).toBe(false)
    fireEvent.pointerDown(trigger, { pointerType: 'touch' })
    fireEvent.click(trigger)
    expect(screen.queryByRole('tooltip')).toBeNull()
  })

  it('closes on a tap anywhere else', async () => {
    render(<Hint content="Explained">term</Hint>)
    const trigger = screen.getByRole('button', { name: 'term' })
    fireEvent.pointerDown(trigger, { pointerType: 'touch' })
    fireEvent.click(trigger)
    expect(screen.getByRole('tooltip')).toBeTruthy()
    // Radix starts listening for outside presses a tick after it opens, and waits for a touch's click.
    await act(() => new Promise((r) => setTimeout(r, 0)))
    fireEvent.pointerDown(document.body, { pointerType: 'touch' })
    fireEvent.click(document.body)
    expect(screen.queryByRole('tooltip')).toBeNull()
  })

  it('stays open through the scroll its own keyboard focus causes, and Escape still closes it', () => {
    // A (?) below the fold on a phone: tabbing to it scrolls the page to it, and Radix closes a tooltip on any scroll
    render(<Hint content="Sign out, then link this account">Already use VisualCI with another sign-in?</Hint>)
    const trigger = screen.getByRole('button', { name: 'Already use VisualCI with another sign-in?' })
    act(() => trigger.focus())
    fireEvent.scroll(document)
    expect(screen.getByRole('tooltip').textContent).toBe('Sign out, then link this account')
    fireEvent.keyDown(trigger, { key: 'Escape' })
    expect(screen.queryByRole('tooltip')).toBeNull()
  })

  it('closes on a scroll once that moment has passed', () => {
    vi.useFakeTimers({ toFake: ['Date'] })
    try {
      render(<Hint content="Explained">term</Hint>)
      const trigger = screen.getByRole('button', { name: 'term' })
      act(() => trigger.focus())
      expect(screen.getByRole('tooltip')).toBeTruthy()
      vi.setSystemTime(Date.now() + 5000)
      fireEvent.scroll(document)
      expect(screen.queryByRole('tooltip')).toBeNull()
    } finally {
      vi.useRealTimers()
    }
  })

  it('opens on keyboard focus and closes on blur', () => {
    render(<Hint content="Since 1 December 2026">3 days ago</Hint>)
    const trigger = screen.getByRole('button', { name: '3 days ago' })
    act(() => trigger.focus())
    expect(screen.getByRole('tooltip').textContent).toBe('Since 1 December 2026')
    act(() => trigger.blur())
    expect(screen.queryByRole('tooltip')).toBeNull()
  })

  it('opens on hover after a short delay, stays open when clicked, and closes when the pointer leaves', () => {
    vi.useFakeTimers()
    render(<Hint content="The full date">yesterday</Hint>)
    const trigger = screen.getByRole('button', { name: 'yesterday' })
    fireEvent.pointerMove(trigger, { pointerType: 'mouse' })
    expect(screen.queryByRole('tooltip')).toBeNull()
    act(() => vi.advanceTimersByTime(500))
    expect(screen.getByRole('tooltip')).toBeTruthy()
    fireEvent.pointerDown(trigger, { pointerType: 'mouse' })
    fireEvent.click(trigger)
    expect(screen.getByRole('tooltip')).toBeTruthy()
    fireEvent.pointerLeave(trigger, { pointerType: 'mouse', clientX: 0, clientY: 0 })
    fireEvent.pointerMove(document, { pointerType: 'mouse', clientX: 900, clientY: 900 })
    expect(screen.queryByRole('tooltip')).toBeNull()
  })

  it('closes on Escape', () => {
    render(<Hint content="Explained">term</Hint>)
    const trigger = screen.getByRole('button', { name: 'term' })
    act(() => trigger.focus())
    expect(screen.getByRole('tooltip')).toBeTruthy()
    fireEvent.keyDown(trigger, { key: 'Escape' })
    expect(screen.queryByRole('tooltip')).toBeNull()
  })
})

describe('Help and Pill', () => {
  it('gives the (?) its label and opens its sentence on focus', () => {
    render(<Help label="About the slug">Part of every address.</Help>)
    const button = screen.getByRole('button', { name: 'About the slug' })
    act(() => button.focus())
    expect(described(button)?.textContent).toBe('Part of every address.')
  })

  it("names an unstable snapshot's likely cause when the server read one, else says what unstable means", () => {
    const fix = "Likely an image that hadn't loaded when one capture was taken: wait for images to load before the screenshot."
    const tip = (pill: ReactElement) => {
      cleanup()
      render(pill)
      const button = screen.getByRole('button', { name: 'What does unstable mean?' })
      act(() => button.focus())
      return described(button)?.textContent
    }
    expect(tip(<UnstablePill how="rerun" fix={fix} />)).toBe(`Another build of this commit came out differently. ${fix}`)
    expect(tip(<UnstablePill how="runs" fix={fix} />)).toBe(`It differed between this build's own test runs. ${fix}`)
    expect(tip(<UnstablePill how="rerun" />)).toBe(UNSTABLE.rerun)
  })

  it('makes a pill with a hint something you can focus or tap, and leaves a plain pill as text', () => {
    const { container } = render(
      <>
        <Pill hint="Explained">explained</Pill>
        <Pill>plain</Pill>
      </>,
    )
    expect(screen.getByRole('button', { name: 'explained' })).toBeTruthy()
    expect(screen.queryByRole('button', { name: 'plain' })).toBeNull()
    expect(container.querySelectorAll('.pill')).toHaveLength(2)
  })
})
