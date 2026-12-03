/** The forges VisualCI signs in with, and their URLs for a repository's merge requests and commits. */
export type ForgeName = 'github' | 'gitlab'

export const FORGE_LABELS: Record<ForgeName, string> = { github: 'GitHub', gitlab: 'GitLab' }

export const forgeLabel = (forge: string) => FORGE_LABELS[forge as ForgeName] ?? forge

export const isForge = (s: string): s is ForgeName => s in FORGE_LABELS

/** The forges the production site offers. The site is static, so this list is the build's: add a forge here once
 * production has its sign-in configured. */
export const PRODUCTION_FORGES: ForgeName[] = ['github']

/** A repository's pull (merge) request and commit pages on its forge. */
export function forgeLinks(forge: string | null | undefined, repo: string | null | undefined) {
  if (!repo) return null
  if (forge === 'github') {
    return { pr: (n: number) => `${repo}/pull/${n}`, commit: (sha: string) => `${repo}/commit/${sha}`, label: 'GitHub' }
  }
  if (forge === 'gitlab') {
    return {
      pr: (n: number) => `${repo}/-/merge_requests/${n}`,
      commit: (sha: string) => `${repo}/-/commit/${sha}`,
      label: 'GitLab',
    }
  }
  return null
}
