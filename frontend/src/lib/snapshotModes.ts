/** A snapshot page's views of a page's images, in the order of their keys (1 to 5). */
export const SNAPSHOT_MODES = ['side', 'diff', 'slider', 'base', 'head'] as const
export type SnapshotMode = (typeof SNAPSHOT_MODES)[number]

/**
 * Whether a snapshot page shows its viewer controls (the view modes, zoom and highlight): only when there are pages to
 * look at. A text snapshot has a view of its own, and one with no pages on either side (an encrypted PDF, sc-10424)
 * has nothing to view, so its page keeps only what reviews it.
 */
export const showsViewer = (isText: boolean, pageCount: number) => !isText && pageCount > 0
