/** A project's threshold and anti-aliasing setting: `null` for both is the default for each snapshot's kind. */
export type DiffOptions = { threshold: number | null; ignore_anti_aliasing: boolean | null }

/** The two choices' labels, with what each does in its tooltip. */
export const COMPARISON_CHOICES = {
  default: { title: 'Default', body: '0.05 for screenshots, with anti-aliasing ignored; exact for PDFs.' },
  custom: { title: 'Custom', body: 'One threshold for every snapshot.' },
} as const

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

/** The project page's one-line summary of what it compares with: "0.05 screenshots · exact PDFs" by default, else
 * "exact match" or "threshold 0.1", with ", anti-aliasing ignored" when it is. */
export function describeDiffOptions(o: DiffOptions): string {
  if (o.threshold === null) return '0.05 screenshots · exact PDFs'
  const base = o.threshold === 0 ? 'exact match' : `threshold ${o.threshold}`
  return o.ignore_anti_aliasing ? `${base}, anti-aliasing ignored` : base
}
