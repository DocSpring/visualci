import { useMutation, useQueryClient } from '@tanstack/react-query'
import { post } from './client'
import { keys } from './hooks'

/** Where a GitLab project added from the web app stands: linked, or waiting for VisualCI's bot to be invited. */
export type GitlabAdded = { state: 'linked' | 'waiting'; project: string; url: string }

/**
 * Add a GitLab project by its URL (admins): linked at once, or waiting for the bot. A project on one of the
 * organization's own GitLabs links with `token`, its access token there.
 */
export function useAddGitlabProject(org: string) {
  const qc = useQueryClient()
  return useMutation({
    mutationFn: (v: { url: string; token?: string }) =>
      post<GitlabAdded>(`/api/ui/orgs/${encodeURIComponent(org)}/gitlab-projects`, v),
    onSuccess: () => qc.invalidateQueries({ queryKey: keys.org(org) }),
  })
}

/** Try a waiting project's link again. */
export function useCheckGitlabProject(org: string, project: string) {
  const qc = useQueryClient()
  return useMutation({
    mutationFn: () =>
      post<GitlabAdded>(`/api/ui/orgs/${encodeURIComponent(org)}/projects/${encodeURIComponent(project)}/gitlab-check`),
    onSuccess: (r) => {
      if (r.state === 'linked') qc.invalidateQueries({ queryKey: keys.project(org, project) })
    },
  })
}

/**
 * Add a Codeberg or Forgejo repository by its URL (admins): linked at once, or a 400 saying what's missing. One on the
 * organization's own Forgejo links with `token`, a token of its user for VisualCI there.
 */
export function useAddForgejoProject(org: string) {
  const qc = useQueryClient()
  return useMutation({
    mutationFn: (v: { url: string; token?: string }) =>
      post<GitlabAdded>(`/api/ui/orgs/${encodeURIComponent(org)}/forgejo-projects`, v),
    onSuccess: () => qc.invalidateQueries({ queryKey: keys.org(org) }),
  })
}
