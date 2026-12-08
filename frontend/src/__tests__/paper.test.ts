import { describe, expect, it } from 'vitest'
import { sizeChange } from '../lib/paper'

// A page whose size changed names its paper sizes when one dpi draws both (Nathan, 8 Dec 2026).
describe('a page size change', () => {
  it('names paper sizes at the dpi that draws both', () => {
    // gotenberg build 6's CSV page, at 140 dpi.
    expect(sizeChange([1190, 1540], [1157, 1637])).toBe('Letter → A4')
    expect(sizeChange([1100, 850], [850, 1100])).toBe('Letter landscape → Letter') // 100 dpi
    expect(sizeChange([842, 595], [595, 842])).toBe('A4 landscape → A4') // 72 dpi
    expect(sizeChange([2480, 3508], [2550, 4200])).toBe('A4 → Legal') // 300 dpi
  })
  it('gives pixels when a size is no paper, or the two need different dpi', () => {
    expect(sizeChange([1440, 900], [1440, 1200])).toBe('1440×900 → 1440×1200 px')
    expect(sizeChange([1190, 1540], [595, 842])).toBe('1190×1540 → 595×842 px') // Letter at 140, A4 at 72
  })
})
