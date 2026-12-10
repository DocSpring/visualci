/** The forges VisualCI signs in with, and their URLs for a repository's merge requests and commits. */
export type ForgeName = 'github' | 'gitlab'

export const FORGE_LABELS: Record<ForgeName, string> = { github: 'GitHub', gitlab: 'GitLab' }

export const forgeLabel = (forge: string) => FORGE_LABELS[forge as ForgeName] ?? forge

export const isForge = (s: string): s is ForgeName => s in FORGE_LABELS

/** The forges the production site offers. The site is static, so this list is the build's: add a forge here once
 * production has its sign-in configured. */
export const PRODUCTION_FORGES: ForgeName[] = ['github', 'gitlab']
