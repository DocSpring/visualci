import { afterEach, describe, expect, it } from 'vitest'
import { act, renderHook } from '@testing-library/react'
import { HIGHLIGHT_DEFAULTS, highlightKey, readHighlight, useModeHighlight } from '../lib/highlightPrefs'
import { SNAPSHOT_MODES, type SnapshotMode } from '../lib/snapshotModes'

// The snapshot page's Highlight is kept per view mode: boxes in Side by side and Diff, off in the others, and changing one
// leaves the rest alone (Nathan, 8 Dec 2026).
describe('the Highlight per view mode', () => {
  afterEach(() => localStorage.clear())

  it('starts Side by side and Diff with boxes and every other mode off', () => {
    expect(SNAPSHOT_MODES.map(readHighlight)).toEqual(['boxes', 'boxes', 'off', 'off', 'off', 'off'])
    expect(HIGHLIGHT_DEFAULTS).toEqual({ side: 'boxes', diff: 'boxes', slider: 'off', base: 'off', head: 'off', onion: 'off' })
  })

  it('keeps each mode under its own key', () => {
    expect(SNAPSHOT_MODES.map(highlightKey)).toEqual([
      'vci-highlight-side',
      'vci-highlight-diff',
      'vci-highlight-slider',
      'vci-highlight-base',
      'vci-highlight-head',
      'vci-highlight-onion',
    ])
  })

  it("doesn't spread the old shared value to every mode", () => {
    localStorage.setItem('vci-highlight', 'outline')
    expect(SNAPSHOT_MODES.map(readHighlight)).toEqual(['boxes', 'boxes', 'off', 'off', 'off', 'off'])
  })

  it("keeps a Diff choice of off made before boxes became its default", () => {
    localStorage.setItem('vci-highlight-diff', 'off')
    expect(readHighlight('diff')).toBe('off')
  })

  it('falls back to the default for a value it no longer knows', () => {
    localStorage.setItem('vci-highlight-diff', 'sparkles')
    expect(readHighlight('diff')).toBe('boxes')
  })

  it('changes and stores only the current mode', () => {
    const { result, rerender } = renderHook(({ mode }: { mode: SnapshotMode }) => useModeHighlight(mode), {
      initialProps: { mode: 'diff' as SnapshotMode },
    })
    expect(result.current[0]).toBe('boxes')
    act(() => result.current[1]('outline'))
    expect(result.current[0]).toBe('outline')
    expect(localStorage.getItem('vci-highlight-diff')).toBe('outline')

    rerender({ mode: 'side' })
    expect(result.current[0]).toBe('boxes')
    act(() => result.current[1]((h) => (h === 'off' ? 'boxes' : 'off')))
    expect(result.current[0]).toBe('off')

    rerender({ mode: 'diff' })
    expect(result.current[0]).toBe('outline')
    expect(localStorage.getItem('vci-highlight-side')).toBe('off')
    expect(localStorage.getItem('vci-highlight-slider')).toBeNull()
  })
})
