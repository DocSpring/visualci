import type { ProjectSettings } from '../api/types'

const host = (url: string | null | undefined) => /^https?:\/\/(?:www\.)?([^/]+)\//i.exec(url ?? '')?.[1]?.toLowerCase()

/** Whether a repository URL is on a server an organization added (its own GitLab or Forgejo), which links with a
 * token: anything that isn't github.com, gitlab.com or codeberg.org. */
export const viaOwnServer = (url: string | null | undefined) => {
  const h = host(url)
  return !!h && !['github.com', 'gitlab.com', 'codeberg.org'].includes(h)
}

/** What linking the repository at `url` needs, or what it does once linked. */
export function repositoryHint(url: string | null | undefined, s: ProjectSettings): string {
  const linked = s.forge_app_installed && s.repository_url === url
  switch (host(url)) {
    case 'gitlab.com':
      return linked && s.forge === 'gitlab'
        ? 'VisualCI’s bot is a member: merge requests get a VisualCI status and comment, and people’s access to this organization follows their role on the project.'
        : 'Linking needs @visualci invited to the project as a Developer (Maintainer adds its webhook), and you as its Maintainer or Owner.'
    case 'codeberg.org':
      return linked && s.forge === 'forgejo'
        ? 'VisualCI’s bot is a collaborator: pull requests get a VisualCI status and comment, and people’s access to this organization follows their permission on the repository.'
        : 'Linking needs visualci added to the repository as a collaborator with Write access, and you as its admin, signed in with Codeberg.'
    default:
      return s.forge_app_installed
        ? 'The VisualCI GitHub App is installed: pull requests get a check, and people’s access to this organization follows their permission on the repository.'
        : 'Linking needs the VisualCI GitHub App installed on the repository, and you to be its admin or maintainer on GitHub.'
  }
}

/** The access token field's hint, for a repository on the organization's own GitLab or Forgejo. */
/** Whether a project on the organization's own server is on GitLab (else Forgejo): its address, or the linked forge. */
export const ownGitlab = (url: string | null | undefined, s: Pick<ProjectSettings, 'forge'>) =>
  /^https?:\/\/gitlab\./i.test(url ?? '') || s.forge === 'gitlab'

/** The access token field's placeholder: the token's own form on that forge. */
export const tokenPlaceholder = (url: string | null | undefined, s: Pick<ProjectSettings, 'forge'>) =>
  ownGitlab(url, s) ? 'glpat-…' : 'A Forgejo access token'

export function tokenHint(url: string | null | undefined, s: ProjectSettings): string {
  if (s.forge_app_installed && s.repository_url === url) {
    const expires = s.forge_token_expires_on ? ` that expires on ${s.forge_token_expires_on}` : ''
    return `Linked with a token${expires}. Paste a new one to replace it; VisualCI never shows it again.`
  }
  return ownGitlab(url, s)
    ? 'A project or group access token: the api scope only, and the Developer role. Stored encrypted.'
    : 'A token of your Forgejo user for VisualCI, with write:repository, write:issue and read:user. Stored encrypted.'
}
