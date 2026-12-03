import type { ReactNode } from 'react'
import { render } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'

/** Render inside a query client that never fetches, and return the DOM for a snapshot. */
export function renderStatic(ui: ReactNode) {
  const client = new QueryClient({ defaultOptions: { queries: { enabled: false, retry: false } } })
  return render(<QueryClientProvider client={client}>{ui}</QueryClientProvider>).asFragment()
}
