import { afterEach, describe, expect, it } from 'vitest'
import { act, cleanup, render, renderHook, screen } from '@testing-library/react'
import { eager, useLoaded } from '../lib/eager'

// A component split out of the page's first script (lib/eager): it draws once its module has loaded, at once when it
// already has, and nothing before (no fallback).
describe('eager', () => {
  afterEach(cleanup)

  it('draws nothing until its module loads, then the component', async () => {
    let resolve!: (m: { Hello: (p: { name: string }) => string }) => void
    const Hello = eager(new Promise<{ Hello: (p: { name: string }) => string }>((r) => (resolve = r)), (m) => m.Hello)
    const { container } = render(<Hello name="Ada" />)
    expect(container.textContent).toBe('')
    await act(async () => resolve({ Hello: ({ name }) => `Hello ${name}` }))
    expect(screen.getByText('Hello Ada')).toBeTruthy()
  })

  it('draws at once when its module has already loaded', async () => {
    const loading = Promise.resolve({ Hi: () => 'Hi' })
    const Hi = eager(loading, (m) => m.Hi)
    await loading
    const { container } = render(<Hi />)
    expect(container.textContent).toBe('Hi')
  })

  it('useLoaded gives the module once loaded, at once for a module eager already saw load', async () => {
    let resolve!: (m: { n: number }) => void
    const loading = new Promise<{ n: number }>((r) => (resolve = r))
    eager(loading, () => () => null)
    const first = renderHook(() => useLoaded(loading))
    expect(first.result.current).toBeUndefined()
    await act(async () => resolve({ n: 1 }))
    expect(first.result.current).toEqual({ n: 1 })
    expect(renderHook(() => useLoaded(loading)).result.current).toEqual({ n: 1 })
  })
})
