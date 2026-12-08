import { describe, expect, it } from 'vitest'
import { onlyCounts } from '../lib/review'

describe('a build’s summary line', () => {
  it('is left out when it only counts what the stats strip shows', () => {
    expect(onlyCounts('8 added')).toBe(true)
    expect(onlyCounts('1,200 added; 3 removed; 1 failed')).toBe(true)
  })

  it('stays when it says more than the counts', () => {
    expect(onlyCounts('home (chrome-linux): changed (2 regions); 8 added')).toBe(false)
    expect(onlyCounts('2 within tolerance')).toBe(false)
    expect(onlyCounts('visualci.yml could hide changes')).toBe(false)
  })
})
