/** A snapshot page's views of a page's images, in the order of their keys (1 to 6). */
export const SNAPSHOT_MODES = ['side', 'diff', 'slider', 'base', 'head', 'onion'] as const
export type SnapshotMode = (typeof SNAPSHOT_MODES)[number]

/**
 * Whether a snapshot page shows its viewer controls (the view modes, zoom and highlight): only when there are pages to
 * look at. A text snapshot has a view of its own, and one with no pages on either side (an encrypted PDF, sc-10424)
 * has nothing to view, so its page keeps only what reviews it.
 */
export const showsViewer = (isText: boolean, pageCount: number) => !isText && pageCount > 0

/**
 * Whether the views of a change (side by side, diff, slider, each version) and the highlight mean anything: only when a
 * page differs from what it's compared with. Every page unchanged is one image each, with nothing to mark (Nathan,
 * 9 Dec 2026: "hide the whole toggle for the 5 options since it's meaningless on an unchanged image. and hide
 * highlight"). The ops are the ones shown, so comparing with the previous build brings them back when it differs.
 */
export const showsComparison = (shownOps: readonly string[]) => shownOps.some((op) => op !== 'unchanged')

/**
 * Whether only one side has pages: every page removed (a PDF now with none) or every page inserted (one that had
 * none). Nothing to compare, so the page shows the side it has, once, as an unchanged one does (9 Dec 2026).
 */
export const oneSided = (shownOps: readonly string[]) =>
  shownOps.length > 0 && (shownOps.every((op) => op === 'removed') || shownOps.every((op) => op === 'inserted'))
