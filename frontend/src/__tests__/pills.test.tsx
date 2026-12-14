import { describe, expect, it } from 'vitest'
import { BuildResult, Pill, ReviewPill, StatCounts, StatePill } from '../components/ui'
import { SnapshotHints, UNSTABLE, UnstablePill } from '../components/SnapshotHints'
import type { BuildSummary, ReviewState, SnapshotState, Stats } from '../api/types'
import { renderStatic } from './render'

const stats = (s: Partial<Stats>): Stats => ({
  total: 0, unchanged: 0, changed: 0, added: 0, removed: 0, ignored: 0, failed: 0, pending: 0, config: 0, ...s,
})

const build = (b: Partial<BuildSummary>): BuildSummary => ({
  number: 3,
  name: 'default',
  branch: 'main',
  commit_sha: 'a1b2c3d4e5f60718293a4b5c6d7e8f9012345678',
  pr_number: null,
  mode: 'ci',
  environment: 'ci',
  state: 'completed',
  review_state: 'none',
  conclusion: 'unchanged',
  stats: stats({ total: 4, unchanged: 4 }),
  created_at: '2026-11-20T09:00:00Z',
  ...b,
})

describe('pills', () => {
  it('tones', () => {
    expect(
      renderStatic(
        <>
          {(['neutral', 'changed', 'added', 'removed', 'info', 'accent'] as const).map((tone) => (
            <Pill key={tone} tone={tone}>
              {tone}
            </Pill>
          ))}
        </>,
      ),
    ).toMatchSnapshot()
  })

  it('snapshot states', () => {
    const states: SnapshotState[] = ['pending', 'unchanged', 'changed', 'added', 'removed', 'ignored', 'failed']
    expect(renderStatic(<>{states.map((s) => <StatePill key={s} state={s} />)}</>)).toMatchSnapshot()
  })

  it('review states', () => {
    const states: ReviewState[] = ['none', 'pending', 'approved', 'rejected', 'auto_approved']
    expect(renderStatic(<>{states.map((s) => <ReviewPill key={s} review={s} />)}</>)).toMatchSnapshot()
  })
})

describe('UnstablePill', () => {
  it.each(['runs', 'rerun', 'capture'] as const)('says unstable, with a (?) that explains %s', (how) => {
    const div = document.createElement('div')
    div.append(renderStatic(<UnstablePill how={how} />))
    const html = div.innerHTML
    expect(html).toContain('unstable')
    expect(html).toContain('aria-label="What does unstable mean?"')
    // Never a native title: the explanation is the (?)'s tooltip.
    expect(html).not.toContain('title=')
    expect(UNSTABLE[how]).toContain('Check before approving')
  })
})

describe('SnapshotHints', () => {
  const text = (s: Parameters<typeof SnapshotHints>[0]['s']) => {
    const div = document.createElement('div')
    div.append(renderStatic(<SnapshotHints s={s} />))
    return div.textContent ?? ''
  }

  it('shows unstable in place of flaky?, only on a change', () => {
    expect(text({ state: 'changed', unstable: 'rerun', flaky: true })).toBe('unstable')
    expect(text({ state: 'changed', flaky: true })).toBe('flaky?')
    expect(text({ state: 'unchanged', unstable: 'rerun' })).toBe('')
    expect(text({ state: 'changed', same_as_build: 4 })).toBe('Same as build #4 (a revert?)')
  })

  it('shows a page switching between two versions in place of flaky?', () => {
    expect(text({ state: 'changed', flaky: true, flip_of_build: 9 })).toBe('Switches between two versions')
    expect(text({ state: 'changed', unstable: 'rerun', flip_of_build: 9 })).toBe('unstable')
  })
})

describe('BuildResult', () => {
  const changed = stats({ total: 4, changed: 1, unchanged: 3 })
  it.each([
    ['processing', build({ state: 'processing', conclusion: null })],
    ['failed', build({ state: 'failed', conclusion: null })],
    ['timed out', build({ state: 'failed', conclusion: 'failed', error_code: 'timed_out' })],
    ['unchanged', build({ review_state: 'auto_approved' })],
    ['changes waiting', build({ conclusion: 'changes', review_state: 'pending', stats: changed })],
    ['changes approved', build({ conclusion: 'changes', review_state: 'approved', stats: changed })],
    ['held with no change of its own', build({ conclusion: 'changes', review_state: 'pending' })],
    ['snapshot failures', build({ conclusion: 'failed' })],
  ])('%s', (_, b) => {
    expect(renderStatic(<BuildResult build={b} />)).toMatchSnapshot()
  })

  // Stranger run 5 (sc-11121): an approved build read "changes · approved", so "done" wasn't clear
  it.each(['approved', 'auto_approved'] as const)('reads only as approved once %s, not as changes', (review_state) => {
    const div = document.createElement('div')
    div.append(renderStatic(<BuildResult build={build({ conclusion: 'changes', review_state, stats: changed })} />))
    expect(div.textContent).toMatch(/approved/)
    expect(div.textContent).not.toMatch(/changes/)
  })
})

describe('StatCounts', () => {
  it('every count, in review order', () => {
    const all = stats({ total: 28, unchanged: 12, changed: 5, added: 3, removed: 2, ignored: 1, failed: 4, pending: 1 })
    expect(renderStatic(<StatCounts stats={all} />)).toMatchSnapshot()
  })
  it('limited', () => {
    expect(renderStatic(<StatCounts stats={stats({ total: 8, changed: 2, added: 1, unchanged: 5 })} limit={2} />)).toMatchSnapshot()
  })
  it('empty', () => {
    expect(renderStatic(<StatCounts stats={stats({})} />)).toMatchSnapshot()
  })
})
