import { queryOptions } from '@tanstack/react-query'
import { request } from '../api/client'

/** What `visualci review`'s server says about its one build: the project, the references folder, the build's page. */
export type LocalInfo = {
  project: string
  references: string
  build: string
  /** A report made in a CI job: approving starts with `visualci fetch`. */
  ci?: boolean
  /** `visualci review` of a run `visualci fetch` brought from CI: its link and commit, whether a fork's pull request
   * made it, and this checkout's commit when it isn't the run's. */
  fetched?: { run: string; commit: string; fork: boolean; head: string | null } | null
}

export const localInfoQuery = queryOptions({
  queryKey: ['local-info'],
  queryFn: () => request<LocalInfo>('GET', '/api/local/info'),
  staleTime: Infinity,
})
