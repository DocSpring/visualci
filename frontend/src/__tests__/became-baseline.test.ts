import { describe, expect, it } from 'vitest'
import { becameBaseline, reviewable } from '../lib/review'

describe('a first build’s new snapshots', () => {
  const first = { review_state: 'auto_approved' as const }
  const pending = { review_state: 'pending' as const }

  it('became the baseline by themselves, so they offer no approve or reject', () => {
    const added = { state: 'added' as const, review: null }
    expect(becameBaseline(first, added)).toBe(true)
    expect(reviewable(first, added)).toBe(false)
  })

  it('stay reviewable in a build that waits for review, or once someone reviewed them', () => {
    expect(reviewable(pending, { state: 'added', review: null })).toBe(true)
    expect(becameBaseline(first, { state: 'added', review: 'rejected' })).toBe(false)
    expect(reviewable(first, { state: 'changed', review: null })).toBe(true)
  })
})
