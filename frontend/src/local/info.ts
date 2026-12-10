import { queryOptions } from '@tanstack/react-query'
import { request } from '../api/client'

/** What `visualci review`'s server says about its one build: the project, the references folder, the build's page. */
export type LocalInfo = { project: string; references: string; build: string }

export const localInfoQuery = queryOptions({
  queryKey: ['local-info'],
  queryFn: () => request<LocalInfo>('GET', '/api/local/info'),
  staleTime: Infinity,
})
