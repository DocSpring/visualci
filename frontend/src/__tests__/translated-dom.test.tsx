import { afterEach, describe, expect, it } from 'vitest'
import { act, cleanup, render } from '@testing-library/react'
import { useEffect, useState, type Dispatch, type SetStateAction } from 'react'
import { guardTranslatedDom } from '../lib/translatedDom'

// What a browser's translator does to a page: each text node moved into a <font> wrapper that React doesn't know.
function translate(el: Element) {
  const walker = document.createTreeWalker(el, NodeFilter.SHOW_TEXT)
  const texts: Text[] = []
  while (walker.nextNode()) texts.push(walker.currentNode as Text)
  for (const text of texts) {
    const font = document.createElement('font')
    font.textContent = `译 ${text.data}`
    text.parentNode!.replaceChild(font, text)
  }
}

let show: Dispatch<SetStateAction<boolean>> = () => {}
function Status() {
  const [busy, setBusy] = useState(true)
  useEffect(() => {
    show = setBusy
  }, [])
  // A conditional text node before a fixed one: React inserts it before "builds", or removes it.
  return <p>{busy && 'Processing '}builds</p>
}

// Each test runs on its own copy of the prototype's methods, so the guard doesn't leak into other tests' DOM.
function withGuard(run: () => void) {
  const { insertBefore, removeChild } = Node.prototype
  guardTranslatedDom()
  try {
    run()
  } finally {
    Object.assign(Node.prototype, { insertBefore, removeChild })
  }
}

describe('a page the browser translated', () => {
  afterEach(cleanup)
  it('throws in React without the guard, as Sentry saw', () => {
    const { container } = render(<Status />)
    translate(container)
    expect(() => act(() => show(false))).toThrow()
    cleanup()
    render(<Status />)
    act(() => show(false))
    expect(() => {
      translate(document.body)
      act(() => show(true))
    }).toThrow()
  })
  it('keeps working with the guard: removals and insertions next to moved text skip that node', () => {
    withGuard(() => {
      const { container } = render(<Status />)
      translate(container)
      act(() => show(false))
      act(() => show(true))
      expect(container.querySelector('p')).not.toBeNull()
      expect(container.textContent).toContain('builds')
    })
  })
})
