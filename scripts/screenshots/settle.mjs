// Our own screenshots, taken the way VisualCI's test clients take them (clients/js/core/src/steady.ts): screenshots
// until two in a row match, the second at once and later ones only while they differ. The steady one is kept. It
// also measures what settling costs: the time the extra captures took, and which pages needed more than two.
// VISUALCI_SETTLE=off takes one capture, for comparing.

const WAITS_MS = [0, 100, 250, 500]

const sleep = (ms) => new Promise((done) => setTimeout(done, ms))

/** A capturer for one run: `capture(take, name)` returns the steady image's bytes, and `report()` says what it cost. */
export function settler(env = process.env) {
  const on = env.VISUALCI_SETTLE !== 'off'
  const late = []
  const never = []
  let shots = 0
  let extraMs = 0
  let totalMs = 0

  async function capture(take, name) {
    const started = performance.now()
    let last = await take()
    const first = performance.now() - started
    shots++
    if (on) {
      let settled = false
      let captures = 1
      for (const ms of WAITS_MS) {
        if (ms) await sleep(ms)
        const next = await take()
        captures++
        settled = last.equals(next)
        last = next
        if (settled) break
      }
      if (!settled) never.push(name)
      else if (captures > 2) late.push(`${name} (${captures})`)
    }
    const took = performance.now() - started
    totalMs += took
    extraMs += took - first
    return last
  }

  function report() {
    const s = (ms) => `${(ms / 1000).toFixed(1)} s`
    if (!on) return `Settling off: ${shots} screenshots took ${s(totalMs)}.`
    const lines = [
      `Settling: ${shots} screenshots took ${s(totalMs)}, of which ${s(extraMs)} went to captures after the first.`,
    ]
    if (late.length) lines.push(`Settled after more than two captures: ${late.join(', ')}`)
    if (never.length) lines.push(`Never settled (the last capture was kept): ${never.join(', ')}`)
    return lines.join('\n')
  }

  return { capture, report }
}

/** What a page still loading shows. A shot with `spinning` leaves spinners out: its spinner is the state it shows. */
export const busy = (shot) => (shot?.spinning ? '.skeleton, [aria-busy="true"]' : '.spinner, .skeleton, [aria-busy="true"]')
