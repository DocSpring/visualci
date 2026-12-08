import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { Landing } from './pages/Landing'
import { TooltipProvider } from './components/Tooltip'

/** The landing page on its own: prerendered to `dist/landing.html` at build time (landing-server.tsx) and hydrated in
 * the browser (landing-client.tsx). The server sends it for `/` to visitors without a session, so they see the page
 * at once instead of the app's loading spinner. */
export function makeLandingClient() {
  return new QueryClient({ defaultOptions: { queries: { retry: false, refetchOnWindowFocus: false } } })
}

export function LandingApp({ client }: { client: QueryClient }) {
  return (
    <QueryClientProvider client={client}>
      <TooltipProvider>
        <Landing />
      </TooltipProvider>
    </QueryClientProvider>
  )
}
