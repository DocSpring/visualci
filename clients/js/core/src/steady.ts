// A steady capture: screenshots are taken until two in a row match, the way Playwright's toHaveScreenshot waits. A
// page that wobbles while it loads (an image arriving, a spinner leaving) settles within a few hundred milliseconds,
// and the settled capture is the one sent. The wobble isn't a change in the product, so it isn't one here either: the
// snapshot's meta records that it took more captures, and the server counts those. A page that never settles is sent
// as captured last and marked unstable, so it's reviewed like any change and never passes unseen.

/** The waits before each capture after the first, while two in a row differ: none at first, then longer. */
export const SETTLE_WAITS_MS = [0, 100, 250, 500] as const

export interface Steady {
  /** The last capture: the steady one when `settled`. */
  image: Uint8Array
  /** How many were taken. */
  captures: number
  /** Whether the last two matched. */
  settled: boolean
}

const sleep = (ms: number) => new Promise<void>((done) => setTimeout(done, ms))

function same(a: Uint8Array, b: Uint8Array): boolean {
  if (a.length !== b.length) return false
  for (let i = 0; i < a.length; i++) if (a[i] !== b[i]) return false
  return true
}

/**
 * Capture with `take` until two captures in a row are the same file. The second is taken at once, and only while
 * they differ does each next one wait longer ([`SETTLE_WAITS_MS`]). With `settle` false, one capture.
 */
export async function steady(
  take: () => Promise<Uint8Array>,
  settle = true,
  wait: (ms: number) => Promise<void> = sleep,
): Promise<Steady> {
  let last = await take()
  if (!settle) return { image: last, captures: 1, settled: true }
  let captures = 1
  for (const ms of SETTLE_WAITS_MS) {
    if (ms) await wait(ms)
    const next = await take()
    captures++
    if (same(last, next)) return { image: next, captures, settled: true }
    last = next
  }
  return { image: last, captures, settled: false }
}

/**
 * What a snapshot's meta says about its captures: `settled_after_captures` when the first two differed and later ones
 * matched, `unsettled_after_captures` when none did (the server marks it unstable), nothing when the first two matched.
 */
export function captureMeta(s: Pick<Steady, 'captures' | 'settled'>): Record<string, number> {
  if (!s.settled) return { unsettled_after_captures: s.captures }
  return s.captures > 2 ? { settled_after_captures: s.captures } : {}
}
