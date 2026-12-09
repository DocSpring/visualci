/** A project's threshold and anti-aliasing setting: `null` for both is the default for each snapshot's kind. */
export type DiffOptions = { threshold: number | null; ignore_anti_aliasing: boolean | null }

/** What a project with no threshold of its own compares with, by kind. */
export const DEFAULT_LABEL = 'Default (0.05 for screenshots, exact for PDFs)'

/** The screenshot default, which a project switching to its own threshold starts from. */
export const SCREENSHOT_DEFAULT: DiffOptions = { threshold: 0.05, ignore_anti_aliasing: true }

/** What to send when a draft's options differ from the saved ones: back to the default, or both values. */
export function diffOptionsChange(
  draft: DiffOptions,
  saved: DiffOptions,
): { default_diff_options: true } | { threshold: number; ignore_anti_aliasing: boolean } | null {
  if (draft.threshold === saved.threshold && draft.ignore_anti_aliasing === saved.ignore_anti_aliasing) return null
  if (draft.threshold === null) return { default_diff_options: true }
  return { threshold: draft.threshold, ignore_anti_aliasing: draft.ignore_anti_aliasing ?? false }
}

/** The project page's one-line summary: "default comparison", "exact match", "threshold 0.1", with ", anti-aliasing
 * ignored" when it is. */
export function describeDiffOptions(o: DiffOptions): string {
  if (o.threshold === null) return 'default comparison'
  const base = o.threshold === 0 ? 'exact match' : `threshold ${o.threshold}`
  return o.ignore_anti_aliasing ? `${base}, anti-aliasing ignored` : base
}
