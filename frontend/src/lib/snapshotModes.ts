/** A snapshot page's views of a page's images, in the order of their keys (1 to 5). */
export const SNAPSHOT_MODES = ['side', 'diff', 'slider', 'base', 'head'] as const
export type SnapshotMode = (typeof SNAPSHOT_MODES)[number]
