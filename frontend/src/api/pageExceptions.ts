import type { Region } from './types'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { del, get } from './client'

/** An also accepted version ("Also accept this version"): builds that render the page exactly like `image_url` pass. */
type AcceptedPage = {
  id: number
  name: string
  platform: string
  page: number
  image_url: string | null
  added_by: string | null
  added_at: string
}
/** An ignored change ("Always ignore changes in these areas"): a change in exactly the same 16 px tiles, by its
 * fingerprint. */
type IgnoredDiff = {
  id: number
  name: string
  platform: string
  page: number
  fingerprint: string
  /** The page it was ignored on, and its size, to box `regions` on it. Null for one from before pages were kept. */
  image_url: string | null
  image_size: [number, number] | null
  regions: Region[] | null
  added_by: string | null
  added_at: string
}
export type PageExceptions = { variants: AcceptedPage[]; ignored: IgnoredDiff[] }
export type PageExceptionKind = 'variant' | 'ignore'

const path = (org: string, project: string) =>
  `/api/ui/orgs/${encodeURIComponent(org)}/projects/${encodeURIComponent(project)}/page-exceptions`
const key = (org: string, project: string) => ['page-exceptions', org, project] as const

/** The project's also accepted versions and ignored changes (sc-11441). */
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
