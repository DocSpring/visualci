// The hints beside a snapshot's state (unstable, flaky?, a revert?), on the build page and the snapshot page only: kept
// out of ui.tsx so their text stays out of the chunk every page shares (the docs page's JS budget).
import type { SnapshotState } from '../api/types'
import { Pill } from './ui'
import { Help } from './Tooltip'

/** What an unstable snapshot's (?) says, by how it was found (`snapshots.unstable`). */
export const UNSTABLE = {
  runs: "It differed between this build's own test runs (visualci test --runs), so the change may be the test's, not the code's. Check before approving.",
  rerun: "Another build of this commit came out differently: maybe a clock, an animation or a font, not the code. Check before approving.",
  capture: 'It kept changing while it was captured: no two screenshots in a row matched. Something was still loading or moving. Check before approving.',
} as const

/** How it was found, before the likely cause the server read from the two captures (`unstable_fix`). */
const UNSTABLE_SEEN = {
  runs: "It differed between this build's own test runs.",
  rerun: 'Another build of this commit came out differently.',
  capture: 'No two screenshots in a row matched.',
} as const

/**
 * A snapshot that came out differently between runs of its commit: the word, and a (?) saying what it means. With
 * `fix`, the (?) names the likely cause and what to change in the test.
 */
export function UnstablePill({ how, fix }: { how: keyof typeof UNSTABLE; fix?: string | null }) {
  return (
    <span className="pill" data-tone="neutral">
      unstable
      <Help label="What does unstable mean?">{fix ? `${UNSTABLE_SEEN[how]} ${fix}` : UNSTABLE[how]}</Help>
    </span>
  )
}

/**
 * The hints beside a snapshot's state, on the build page and the snapshot page: unstable (it differed between runs of
 * its commit), else "Switches between two versions" (reviewers approved two in turn, again and again), else flaky? (it
 * flipped back and forth over recent builds), and "Same as build #N" (a revert?).
 */
export function SnapshotHints({
  s,
}: {
  s: {
    state: SnapshotState
    unstable?: keyof typeof UNSTABLE | null
    unstable_fix?: string | null
    flaky?: boolean
    same_as_build?: number
    flip_of_build?: number
  }
}) {
  return (
    <>
      {s.unstable && s.state !== 'unchanged' && s.state !== 'ignored' ? (
        <UnstablePill how={s.unstable} fix={s.unstable_fix} />
      ) : s.flip_of_build != null ? (
        <Pill
          tone="neutral"
          hint={`Reviewers kept approving whichever version came up. Build #${s.flip_of_build} approved this one. To accept both, use Also accept this version on its page.`}
        >
          Switches between two versions
        </Pill>
      ) : s.flaky && (
        <Pill
          tone="neutral"
          hint="It flipped back and forth over recent builds: maybe the time or an animation. Re-run this job on the same commit to find out."
        >
          flaky?
        </Pill>
      )}
      {s.same_as_build != null && (
        <Pill tone="neutral" hint="Its content matches this earlier build: a revert, a flip whose baseline changed, or a branch behind the default branch. Was undoing that intended?">
          Same as build #{s.same_as_build} (a revert?)
        </Pill>
      )}
    </>
  )
}
