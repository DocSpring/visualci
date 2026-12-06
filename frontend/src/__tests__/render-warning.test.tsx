import { afterEach, describe, expect, it } from 'vitest'
import { cleanup, render } from '@testing-library/react'
import { RenderWarning, isEncrypted } from '../components/RenderWarning'

// A render's warning: a PDF drawn with a fallback, or one the renderer couldn't open without its password (sc-10424).
describe('the render warning', () => {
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
  it('tells an encrypted PDF apart by its warning', () => {
    expect(isEncrypted("encrypted: VisualCI can't open this PDF without its password")).toBe(true)
    expect(isEncrypted('page 2 couldn\'t be drawn')).toBe(false)
    expect(isEncrypted(null)).toBe(false)
  })
})
