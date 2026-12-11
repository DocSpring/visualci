import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { cleanup, render } from '@testing-library/react'
import { useRef } from 'react'
import { usePageInView } from '../lib/usePageInView'

// The snapshot page's rail marks the page in view. An observer's call names only the pages that changed, so the hook
// keeps the ones in the band; at the top of the window it's page 1 (the PDF shot's rail landed on page 2 on some runs).
let report: (entries: { target: Element; isIntersecting: boolean }[]) => void
beforeEach(() => {
  globalThis.IntersectionObserver = class {
    constructor(cb: typeof report) {
      report = cb
    }
    observe() {}
    disconnect() {}
  } as unknown as typeof IntersectionObserver
})
afterEach(() => {
  cleanup()
  window.scrollY = 0
})

function Pages({ onActive }: { onActive: (i: number) => void }) {
  const refs = useRef<(HTMLElement | null)[]>([])
  usePageInView(refs, 3, onActive, 'one')
  return (
    <>
      {[0, 1, 2].map((i) => (
        <article key={i} data-index={i} ref={(el) => void (refs.current[i] = el)} />
      ))}
    </>
  )
}

const at = (el: Element, top: number) => (el.getBoundingClientRect = () => ({ top }) as DOMRect)

describe('the page in view', () => {
  it('is page 1 at the top of the window, whichever page crossed the band last', () => {
    const onActive = vi.fn()
    const { container } = render(<Pages onActive={onActive} />)
    report([{ target: container.querySelectorAll('article')[1], isIntersecting: true }])
    expect(onActive).toHaveBeenLastCalledWith(0)
  })

  it('once scrolled, is the highest page in the band, counting pages an earlier call reported', () => {
    const onActive = vi.fn()
    const { container } = render(<Pages onActive={onActive} />)
    const [, second, third] = container.querySelectorAll('article')
    at(second, 130)
    at(third, 300)
    window.scrollY = 800
    report([{ target: second, isIntersecting: true }])
    report([{ target: third, isIntersecting: true }])
    expect(onActive).toHaveBeenLastCalledWith(1)
    report([{ target: second, isIntersecting: false }])
    expect(onActive).toHaveBeenLastCalledWith(2)
  })
})
