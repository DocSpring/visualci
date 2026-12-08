import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { DocsPage, type DocsPageData } from './pages/DocsPage'
import { TooltipProvider } from './components/Tooltip'

/** A docs page on its own: prerendered to dist/docs/.../index.html at build time (docs-server.tsx, called by
 * scripts/prerender.mjs) and hydrated in the browser (docs-client.tsx) from the page data in the HTML. */
export function makeDocsClient() {
  return new QueryClient({ defaultOptions: { queries: { retry: false, refetchOnWindowFocus: false } } })
}

export function DocsApp({ client, page }: { client: QueryClient; page: DocsPageData }) {
  return (
    <QueryClientProvider client={client}>
      <TooltipProvider>
        <DocsPage page={page} />
      </TooltipProvider>
    </QueryClientProvider>
  )
}
