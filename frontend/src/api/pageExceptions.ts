import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { del, get, post } from './client'
import { buildPath, useBuildAction } from './hooks'
import type { BuildSummary, Region } from './types'

/** The build and snapshot a row was made on, for a link to that page (sc-11457). Null on rows from before, and once
 * retention has removed the build. */
type MadeOn = { build: number; snapshot: string } | null

/** An also accepted version ("Also accept this version"): builds that render the page exactly like `image_url` pass. */
type AcceptedPage = {
  id: number
  name: string
  platform: string
  page: number
  /** Whether it's a PDF's page; null once the snapshot it was made on is gone. */
  document: boolean | null
  image_url: string | null
  made_on: MadeOn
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
  /** Whether it's a PDF's page; null once the snapshot it was made on is gone. */
  document: boolean | null
  fingerprint: string
  /** The page it was ignored on, and its size, to box `regions` on it. Null for one from before pages were kept. */
  image_url: string | null
  image_size: [number, number] | null
  regions: Region[] | null
  made_on: MadeOn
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

/** Remove one: later builds compare that page as if it had never been accepted or ignored. `undo` is the removed row,
 * sealed, for [`useRestorePageException`]. */
export function useRemovePageException(org: string, project: string) {
  const qc = useQueryClient()
  return useMutation({
    mutationFn: ({ kind, id }: { kind: PageExceptionKind; id: number }) =>
      del<{ removed: number; undo: string }>(`${path(org, project)}/${kind}/${id}`),
    onSuccess: () => qc.invalidateQueries({ queryKey: key(org, project) }),
  })
}

/** The toast's Undo after Remove: puts the row back as it was (sc-11457). */
export function useRestorePageException(org: string, project: string) {
  const qc = useQueryClient()
  return useMutation({
    mutationFn: ({ kind, undo }: { kind: PageExceptionKind; undo: string }) =>
      post<{ restored: number }>(`${path(org, project)}/${kind}/restore`, { undo }),
    onSuccess: () => qc.invalidateQueries({ queryKey: key(org, project) }),
  })
}

/** Who ignored a page's change ("Always ignore changes in these areas"), and when: `PageRow.ignored_by`. */
export type IgnoredBy = { id: number; added_by: string | null; added_agent: string | null; added_at: string }

type PageActionVars = { snapshotId: string; position: number; action: PageExceptionKind }
const pageActionPath = (org: string, project: string, n: number, v: PageActionVars) =>
  `${buildPath(org, project, n)}/snapshots/${encodeURIComponent(v.snapshotId)}/pages/${v.position}/${v.action}`

/** A changed page's "Also accept this version" or "Always ignore changes in these areas". */
export function usePageAction(org: string, project: string, n: number) {
  return useBuildAction(org, project, n, (v: PageActionVars) => post<BuildSummary>(pageActionPath(org, project, n, v)))
}

/** The toast's Undo after a page review: removes what the action added and puts the page back to changed. */
export function useUndoPageAction(org: string, project: string, n: number) {
  return useBuildAction(org, project, n, (v: PageActionVars) => del<BuildSummary>(pageActionPath(org, project, n, v)))
}
