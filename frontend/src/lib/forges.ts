/** The forges VisualCI signs in with, and their URLs for a repository's merge requests and commits. */
export type ForgeName = 'github' | 'gitlab' | 'forgejo'

/** Forgejo's label is Codeberg's, the Forgejo VisualCI signs in with (a server's own Forgejo is named by its address). */
export const FORGE_LABELS: Record<ForgeName, string> = { github: 'GitHub', gitlab: 'GitLab', forgejo: 'Codeberg' }

export const forgeLabel = (forge: string) => FORGE_LABELS[forge as ForgeName] ?? forge

export const isForge = (s: string): s is ForgeName => s in FORGE_LABELS

/** The forges the production site offers. The site is static, so this list is the build's: add a forge here once
 * production has its sign-in configured. */
export const PRODUCTION_FORGES: ForgeName[] = ['github', 'gitlab', 'forgejo']

/** What a project's forge calls a proposed change: GitLab's merge requests, everyone else's pull requests. Every
 * project screen names them through this, so a GitLab project never reads "pull request". */
export type ChangeRequestWords = { one: string; many: string; One: string; Many: string; short: string }

const PULL_REQUEST: ChangeRequestWords = {
  one: 'pull request',
  many: 'pull requests',
  One: 'Pull request',
  Many: 'Pull requests',
  short: 'PR',
}
const MERGE_REQUEST: ChangeRequestWords = {
  one: 'merge request',
  many: 'merge requests',
  One: 'Merge request',
  Many: 'Merge requests',
  short: 'MR',
}

/** The words for `forge`: its name (`gitlab`) or its label (`GitLab`); pull requests when it isn't known. */
export const changeRequestWords = (forge: string | null | undefined): ChangeRequestWords =>
  forge?.toLowerCase() === 'gitlab' ? MERGE_REQUEST : PULL_REQUEST
