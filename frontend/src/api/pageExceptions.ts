import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { del, get } from './client'

/** A page also accepted ("Also accept this"): builds that draw it like `image_url` pass. */
type AcceptedPage = {
  id: number
  name: string
  platform: string
  page: number
  image_url: string | null
  added_by: string | null
  added_at: string
}
/** A diff always ignored ("Always ignore this diff"), by its fingerprint. */
type IgnoredDiff = {
  id: number
  name: string
  platform: string
  fingerprint: string
  added_by: string | null
  added_at: string
}
export type PageExceptions = { variants: AcceptedPage[]; ignored: IgnoredDiff[] }
export type PageExceptionKind = 'variant' | 'ignore'

const path = (org: string, project: string) =>
  `/api/ui/orgs/${encodeURIComponent(org)}/projects/${encodeURIComponent(project)}/page-exceptions`
const key = (org: string, project: string) => ['page-exceptions', org, project] as const

/** The project's also-accepted pages and always-ignored diffs (sc-11441). */
export function usePageExceptions(org: string, project: string) {
  return useQuery({ queryKey: key(org, project), queryFn: () => get<PageExceptions>(path(org, project)) })
}

/** Remove one: later builds compare that page as if it had never been accepted or ignored. */
export function useRemovePageException(org: string, project: string) {
  const qc = useQueryClient()
  return useMutation({
    mutationFn: ({ kind, id }: { kind: PageExceptionKind; id: number }) => del(`${path(org, project)}/${kind}/${id}`),
    onSuccess: () => qc.invalidateQueries({ queryKey: key(org, project) }),
  })
}
