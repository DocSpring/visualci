import { describe, expect, it } from 'vitest'
import { SETTLE_WAITS_MS, captureMeta, steady } from '../src/index.js'

/** A page whose captures are these bytes in turn (the last repeats), and the waits taken between them. */
function page(...frames: number[]) {
  const waits: number[] = []
  let i = 0
  const take = async () => new Uint8Array([frames[Math.min(i++, frames.length - 1)]])
  const wait = async (ms: number) => {
    waits.push(ms)
  }
  return { take, wait, waits, taken: () => i }
}

describe('steady', () => {
  it('compares the second capture at once, and stops when it matches', async () => {
    const p = page(1, 1)
    const s = await steady(p.take, true, p.wait)
    expect([s.captures, s.settled, p.waits]).toEqual([2, true, []])
    expect(captureMeta(s)).toEqual({})
  })

  it('waits longer only while captures differ, and sends the steady one', async () => {
    // An image arriving: the placeholder, then the picture twice
    const p = page(1, 2, 2)
    const s = await steady(p.take, true, p.wait)
    expect([s.image[0], s.captures, s.settled, p.waits]).toEqual([2, 3, true, [100]])
    const later = page(1, 2, 3, 3)
    const l = await steady(later.take, true, later.wait)
    expect([l.captures, later.waits]).toEqual([4, [100, 250]])
    expect(captureMeta(l)).toEqual({ settled_after_captures: 4 })
  })

  it('gives up after the last wait, and says it never settled', async () => {
    const p = page(1, 2, 3, 4, 5, 6)
    const s = await steady(p.take, true, p.wait)
    expect([s.image[0], s.captures, s.settled]).toEqual([5, 5, false])
    expect(p.waits).toEqual(SETTLE_WAITS_MS.filter((ms) => ms > 0))
    expect(captureMeta(s)).toEqual({ unsettled_after_captures: 5 })
  })

  it('takes one capture when settling is off', async () => {
    const p = page(1, 2)
    const s = await steady(p.take, false, p.wait)
    expect([s.captures, p.taken(), captureMeta(s)]).toEqual([1, 1, {}])
  })
})
