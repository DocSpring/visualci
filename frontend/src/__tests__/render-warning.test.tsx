import { afterEach, beforeAll, describe, expect, it } from 'vitest'
import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { RenderWarning, byStructure, isEmpty, isEncrypted } from '../components/RenderWarning'

// A render's warning: a PDF drawn with a fallback, or one the renderer couldn't open without its password (sc-10424).
describe('the render warning', () => {
  // jsdom has no ResizeObserver, which the open tooltip's positioning uses.
  beforeAll(() => {
    globalThis.ResizeObserver ??= class {
      observe() {}
      unobserve() {}
      disconnect() {}
    } as unknown as typeof ResizeObserver
  })
  afterEach(cleanup)
  it('says a drawn PDF has a warning', () => {
    const { container } = render(<RenderWarning warning="page 2 couldn't be drawn: Unknown shading type 99" />)
    expect(container.textContent).toBe("Drawn with a warning: page 2 couldn't be drawn: Unknown shading type 99")
  })
  it('explains an encrypted PDF under its own heading', () => {
    const { container } = render(
      <RenderWarning warning="encrypted: VisualCI can't open this PDF without its password, so it has no pages to show." />,
    )
    expect(container.textContent).toBe(
      "Encrypted: VisualCI can't open this PDF without its password, so it has no pages to show.",
    )
  })
  it('says a PDF with no pages has none, and how it compares', () => {
    const { container } = render(<RenderWarning warning="empty: this PDF has no pages." />)
    expect(isEmpty('empty: this PDF has no pages.')).toBe(true)
    expect(isEncrypted('empty: this PDF has no pages.')).toBe(false)
    expect(container.textContent).toBe(
      'No pages: this PDF has none. It matches another PDF with none, and a base with pages shows as a change.',
    )
  })
  it('says what a structure comparison misses, in a tooltip', () => {
    const warning =
      "encrypted: VisualCI can't open this PDF without its password, so it has no pages to show. It's compared by its structure."
    render(<RenderWarning warning={warning} />)
    expect(byStructure(warning)).toBe(true)
    const help = screen.getByRole('button', { name: 'What does it miss?' })
    fireEvent.pointerDown(help, { pointerType: 'touch' })
    fireEvent.click(help)
    expect(screen.getByRole('tooltip').textContent).toContain(
      "An edit that keeps every encrypted length the same isn't seen.",
    )
  })
  it('lists what changed in an encrypted PDF', () => {
    const warning =
      "encrypted: VisualCI can't open this PDF without its password, so it has no pages to show. It's compared by its structure."
    const { getAllByRole, container } = render(
      <RenderWarning warning={warning} changes={['Page 1: 612 × 792 pt → 595 × 792 pt', '1 page → 2 pages']} />,
    )
    expect(container.textContent).toContain('What changed:')
    expect(getAllByRole('listitem').map((li) => li.textContent)).toEqual([
      'Page 1: 612 × 792 pt → 595 × 792 pt',
      '1 page → 2 pages',
    ])
  })
  it('gives a PDF compared by its file no tooltip', () => {
    const { queryByRole } = render(
      <RenderWarning warning="encrypted: VisualCI can't open this PDF without its password, so it has no pages to show. It's compared by its file: unchanged only when the bytes are the same." />,
    )
    expect(queryByRole('button')).toBeNull()
  })
  it('tells an encrypted PDF apart by its warning', () => {
    expect(isEncrypted("encrypted: VisualCI can't open this PDF without its password")).toBe(true)
    expect(isEncrypted('page 2 couldn\'t be drawn')).toBe(false)
    expect(isEncrypted(null)).toBe(false)
  })
})
