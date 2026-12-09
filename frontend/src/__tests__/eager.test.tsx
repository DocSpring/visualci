import { afterEach, describe, expect, it } from 'vitest'
import { act, cleanup, render, renderHook, screen } from '@testing-library/react'
import { eager, soon, useLoaded } from '../lib/eager'

type Hello = { Hello: (p: { name: string }) => string }

/** A module whose load the test finishes, and how many times it was started. */
function pending<M>() {
  let resolve!: (m: M) => void
  let starts = 0
  const load = () => {
    starts++
    return new Promise<M>((r) => (resolve = r))
  }
  return { load, finish: (m: M) => resolve(m), starts: () => starts }
}

// A component split out of the page's first script (lib/eager): it draws once its module has loaded, at once when it
// already has, and nothing before (no fallback).
describe('eager', () => {
  afterEach(cleanup)

  it('draws nothing until its module loads, then the component', async () => {
    const m = pending<Hello>()
    const Hello = eager(soon(m.load), (x) => x.Hello)
    const { container } = render(<Hello name="Ada" />)
    expect(container.textContent).toBe('')
    await act(async () => m.finish({ Hello: ({ name }) => `Hello ${name}` }))
    expect(screen.getByText('Hello Ada')).toBeTruthy()
  })

  it('draws at once when its module has already loaded', async () => {
    const loader = soon(() => Promise.resolve({ Hi: () => 'Hi' }))
    await loader()
    const Hi = eager(loader, (x) => x.Hi)
    expect(render(<Hi />).container.textContent).toBe('Hi')
  })

  it('soon starts at once, or later only when something needs it, and loads once', async () => {
    const early = pending<{ n: number }>()
    soon(early.load)
    expect(early.starts()).toBe(1)

    const later = pending<{ n: number }>()
    const loader = soon(later.load, false)
    const unwanted = renderHook(() => useLoaded(loader, false))
    expect(later.starts()).toBe(0)
    unwanted.unmount()

    const first = renderHook(() => useLoaded(loader))
    expect(later.starts()).toBe(1)
    expect(first.result.current).toBeUndefined()
    await act(async () => later.finish({ n: 1 }))
    expect(first.result.current).toEqual({ n: 1 })
    expect(renderHook(() => useLoaded(loader)).result.current).toEqual({ n: 1 })
    expect(later.starts()).toBe(1)
  })
})
