// cigen's pass store on the account page (`/api/ui/me/cigen`, app/src/auth/cigen_account.rs)
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { get, post, request } from './client'

/** A repository's passes, as an owner's summary lists them. `name` is the newest record's `owner/name`. */
export type CigenRepository = {
  id: number
  name: string | null
  passes: number
  trusted: number
  newest: string
  trusted_refs: string[]
}

/** A GitHub owner whose passes the signed-in person sees; `manage` when they may purge and set trusted refs. */
export type CigenOwner = {
  id: string
  login: string
  kind: 'User' | 'Organization'
  manage: boolean
  passes: number
  cap: number
  recorded_today: number
  repositories: CigenRepository[]
}

export type CigenPass = {
  key: string
  job: string
  trusted: boolean
  sha: string
  ref: string
  run_url: string | null
  recorded_at: string
  last_hit_at: string
}

type CigenEvent = {
  kind: 'recorded' | 'expired' | 'purged'
  trusted: boolean
  sha: string
  ref: string
  by: string | null
  at: string
}

/** Why a job with `key` ran: its live passes, else its history and the job's newest pass with another key. */
export type CigenWhy = { key: string; passes: CigenPass[]; events: CigenEvent[]; newest_of_job: CigenPass | null }

/** What a purge deletes: an owner's passes, one repository's, or a job's or key prefix's in a repository. */
export type CigenPurge = { repository_id?: string; job?: string; prefix?: string }

const owners = ['cigen', 'owners'] as const
const base = (owner: string, repository?: number) =>
  `/api/ui/me/cigen/${owner}${repository == null ? '' : `/repositories/${repository}`}`

export function useCigenOwners() {
  return useQuery({ queryKey: owners, queryFn: () => get<{ owners: CigenOwner[] }>('/api/ui/me/cigen') })
}

export function useCigenPasses(owner: string, repository: number, job: string) {
  const q = job ? `?job=${encodeURIComponent(job)}` : ''
  return useQuery({
    queryKey: ['cigen', 'passes', owner, repository, job],
    queryFn: () => get<{ passes: CigenPass[] }>(`${base(owner, repository)}/passes${q}`),
  })
}

export function useCigenWhy(owner: string, repository: number, key: string) {
  return useQuery({
    queryKey: ['cigen', 'why', owner, repository, key],
    queryFn: () => get<CigenWhy>(`${base(owner, repository)}/why?key=${encodeURIComponent(key)}`),
    enabled: key !== '',
    retry: false,
  })
}

/** Purges, and refreshes everything the page shows about passes (and the menu's link). */
export function useCigenPurge(owner: string) {
  const qc = useQueryClient()
  return useMutation({
    mutationFn: (what: CigenPurge) => post<{ purged: number }>(`${base(owner)}/purge`, what),
    onSuccess: () => {
      qc.invalidateQueries({ queryKey: ['cigen'] })
      qc.invalidateQueries({ queryKey: ['me'] })
    },
  })
}

export function useCigenTrustedRefs(owner: string, repository: number) {
  const qc = useQueryClient()
  return useMutation({
    mutationFn: (patterns: string[]) =>
      request<{ trusted_refs: string[] }>('PUT', `${base(owner, repository)}/trusted-refs`, { patterns }),
    onSuccess: () => qc.invalidateQueries({ queryKey: owners }),
  })
}
