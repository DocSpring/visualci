import { describe, expect, it } from 'vitest'
import { describeDiffOptions, diffOptionsChange } from '../lib/diffOptions'

describe('a project’s comparison', () => {
  const exact = { threshold: 0, ignore_anti_aliasing: false }
  const unset = { threshold: null, ignore_anti_aliasing: null }

  it('sends nothing when it didn’t change', () => {
    expect(diffOptionsChange(exact, exact)).toBeNull()
    expect(diffOptionsChange(unset, unset)).toBeNull()
  })

  it('goes back to the default with one flag, and sends both values otherwise', () => {
    expect(diffOptionsChange(unset, exact)).toEqual({ default_diff_options: true })
    expect(diffOptionsChange({ threshold: 0.05, ignore_anti_aliasing: true }, unset)).toEqual({
      threshold: 0.05,
      ignore_anti_aliasing: true,
    })
    expect(diffOptionsChange({ threshold: 0, ignore_anti_aliasing: true }, exact)).toEqual({ threshold: 0, ignore_anti_aliasing: true })
  })

  it('is summed up in a few words', () => {
    expect(describeDiffOptions(unset)).toBe('0.05 screenshots · exact PDFs')
    expect(describeDiffOptions(exact)).toBe('exact match')
    expect(describeDiffOptions({ threshold: 0, ignore_anti_aliasing: true })).toBe('exact match, anti-aliasing ignored')
    expect(describeDiffOptions({ threshold: 0.1, ignore_anti_aliasing: false })).toBe('threshold 0.1')
  })
})
