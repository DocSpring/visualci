import { post } from '../api/client'

// Custom events for Plausible (pa.docspring.com). Only production builds load its script (analytics.ts), so in dev,
// previews and the screenshot build `window.plausible` is missing and these send nothing. A page view records only
// the path, never the query, so something the URL can't show (which link opened a form) needs an event of its own.
// Each event name needs a goal of the same name in Plausible's site settings before it shows in the dashboard.

type Plausible = (event: string, options?: { props?: Record<string, string> }) => void

/** Where "Create a project by hand" was opened from: the setup checklist, the org page's empty state when the
 * checklist is hidden, Settings' GitHub section (`/<org>?create=1`), or the New project button. */
export type CreateFormSource = 'checklist' | 'empty-state' | 'settings' | 'new-project'

/** The create-project form opened, from `source`: Plausible's event, and the server's onboarding step (once per
 * person, for the stuck alert). Neither is ever in the way. */
export function trackCreateFormOpened(source: CreateFormSource): void {
  const plausible = (window as { plausible?: Plausible }).plausible
  plausible?.('Create form opened', { props: { source } })
  post('/api/ui/me/create-form-opened').catch(() => {})
}

/** The setup prompt for a coding agent was copied: the server's onboarding step (once per person, for the stuck
 * alerts). Never in the way. */
export function trackPromptCopied(): void {
  post('/api/ui/me/prompt-copied').catch(() => {})
}
