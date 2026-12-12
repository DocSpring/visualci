import type { ReactNode } from 'react'
import { render } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { CommentsProvider } from '../components/Comments'

/** Render inside a query client that never fetches, and return the DOM for a snapshot. */
export function renderStatic(ui: ReactNode) {
  const client = new QueryClient({ defaultOptions: { queries: { enabled: false, retry: false } } })
  return render(<QueryClientProvider client={client}>{ui}</QueryClientProvider>).asFragment()
}

/** Render a snapshot page's images and comment controls: build 3 of acme/web, its snapshot s1, no comments yet, and a
 * viewer who may comment. A query client that never fetches. */
export function renderWithComments(ui: ReactNode) {
  const client = new QueryClient({ defaultOptions: { queries: { enabled: false, retry: false } } })
  return render(
    <QueryClientProvider client={client}>
      <CommentsProvider
        org="acme"
        project="web"
        build={3}
        snapshotId="s1"
        threads={[]}
        compared={{ kind: 'baseline' }}
        previousBuild={null}
        showPrevious={() => {}}
        canComment
        canResolve
      >
        {ui}
      </CommentsProvider>
    </QueryClientProvider>,
  )
}
