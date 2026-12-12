import { act, cleanup, fireEvent, screen } from '@testing-library/react'
import { vi } from 'vitest'

// jsdom has no ResizeObserver, which Radix's positioning uses to follow its anchor.
globalThis.ResizeObserver ??= class {
  observe() {}
  unobserve() {}
  disconnect() {}
} as unknown as typeof ResizeObserver

/** What an overlay's hover tooltip says, once the pointer has rested on it. It unmounts what was rendered, tooltip
 * included, so call it after reading anything else. */
export function hovered(el: HTMLElement): string | null {
  vi.useFakeTimers()
  try {
    fireEvent.pointerMove(el, { pointerType: 'mouse' })
    act(() => vi.advanceTimersByTime(500))
    const text = screen.queryByRole('tooltip')?.textContent ?? null
    cleanup()
    return text
  } finally {
    vi.useRealTimers()
  }
}
