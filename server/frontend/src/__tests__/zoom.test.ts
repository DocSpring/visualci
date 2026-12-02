import { describe, expect, it } from 'vitest'
import { captureScale, nextZoom, shotWidth } from '../lib/zoom'

describe('image zoom', () => {
  it('reads the capture scale from the name', () => {
    expect(captureScale('screenshots/app/account/390-light-2x')).toBe(2)
    expect(captureScale('home@3x.png')).toBe(3)
    expect(captureScale('dashboard/390-light')).toBe(1)
    expect(captureScale('receipt.pdf')).toBe(1)
  })

  it('never shows an image larger than its own size', () => {
    // A 390-wide phone screenshot at scale 2 has 780 pixels: its own size is 390.
    expect(shotWidth([780, 1688], 2, '100')).toBe('390px')
    expect(shotWidth([780, 1688], 2, '200')).toBe('780px')
    // Fitted: at most its own width, fitted to the screen's height, but no narrower than 360 (or its own width).
    expect(shotWidth([390, 844], 1, 'fit')).toBe('min(390px, max(calc(var(--fit-h) * 0.4621), 360px))')
    expect(shotWidth([195, 420], 1, 'fit')).toBe('min(195px, max(calc(var(--fit-h) * 0.4643), 195px))')
  })

  it('zooms in on a click, and back out', () => {
    expect(nextZoom('fit', 600, 1440)).toBe('100')
    expect(nextZoom('fit', 390, 390)).toBe('200')
    expect(nextZoom('100', 1440, 1440)).toBe('fit')
    expect(nextZoom('200', 780, 390)).toBe('fit')
  })
})
