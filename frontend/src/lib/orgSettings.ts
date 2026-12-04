import type { GithubInstallation, Org } from '../api/types'
import { isForge } from './forges'

/** Where an installation of the GitHub App is managed on GitHub: a person's own settings, or the organization's. */
export function githubManageUrl(i: Pick<GithubInstallation, 'installation_id' | 'account_login' | 'account_type'>): string {
  const id = encodeURIComponent(i.installation_id)
  return i.account_type === 'Organization'
    ? `https://github.com/organizations/${encodeURIComponent(i.account_login)}/settings/installations/${id}`
    : `https://github.com/settings/installations/${id}`
}

/** Why the person can't leave the organization, or `null` when they can (the server checks the same). */
export function leaveRefusal(o: Pick<Org, 'personal' | 'source' | 'role' | 'members'>): string | null {
  if (o.personal) return 'It’s your own organization.'
  if (isForge(o.source)) return 'Your access follows your permission on its repositories on GitHub.'
  if (o.role === 'admin' && o.members.filter((m) => m.role === 'admin').length <= 1) return 'Make someone else an admin first.'
  return null
}

/** A threshold typed into the form: a number from 0 to 1, or `null`. */
export function parseThreshold(text: string): number | null {
  if (text.trim() === '') return null
  const n = Number(text)
  return Number.isFinite(n) && n >= 0 && n <= 1 ? n : null
}
