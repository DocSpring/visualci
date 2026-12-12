import { useCallback, useState } from 'react'
import { HIGHLIGHTS, type Highlight } from '../components/Regions'
import { SNAPSHOT_MODES, type SnapshotMode } from './snapshotModes'

/**
 * Each view mode keeps its own Highlight, so turning boxes off in one leaves the others as they were. Side by side
 * and Diff start with boxes, so a changed snapshot opens with its changes marked (Nathan, 8 Dec 2026: with them off
 * "it's really hard to actually spot any difference"); the rest start off: in Slider dragging the bar shows the change,
 * and Baseline and This build show one image whole.
 */
export const HIGHLIGHT_DEFAULTS: Record<SnapshotMode, Highlight> = {
  side: 'boxes',
  diff: 'boxes',
  slider: 'off',
  base: 'off',
  head: 'off',
  // The onion skin blends the two images and draws nothing over them: it has no highlight
  onion: 'off',
}

/**
 * The localStorage key of one mode's Highlight. The shared `vci-highlight` of before isn't read: each mode starts at
 * its default.
 */
export const highlightKey = (mode: SnapshotMode) => `vci-highlight-${mode}`

export function readHighlight(mode: SnapshotMode): Highlight {
  try {
    const v = localStorage.getItem(highlightKey(mode)) as Highlight | null
    return v && HIGHLIGHTS.includes(v) ? v : HIGHLIGHT_DEFAULTS[mode]
  } catch {
    return HIGHLIGHT_DEFAULTS[mode]
  }
}

function writeHighlight(mode: SnapshotMode, value: Highlight) {
  try {
    localStorage.setItem(highlightKey(mode), value)
  } catch {
    // Storage off (private mode): the choice lasts for this page only.
  }
}

/** The current mode's Highlight and its setter, which also takes an updater like useState's. */
export function useModeHighlight(mode: SnapshotMode) {
  const [values, setValues] = useState(
    () => Object.fromEntries(SNAPSHOT_MODES.map((m) => [m, readHighlight(m)])) as Record<SnapshotMode, Highlight>,
  )
  const set = useCallback(
    (next: Highlight | ((current: Highlight) => Highlight)) =>
      setValues((all) => {
        const value = typeof next === 'function' ? next(all[mode]) : next
        writeHighlight(mode, value)
        return { ...all, [mode]: value }
      }),
    [mode],
  )
  return [values[mode], set] as const
}
