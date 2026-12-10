// `visualci review`'s screens (local.html): the app's build and snapshot pages, for the one build the CLI serves.
import React from 'react'
import ReactDOM from 'react-dom/client'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { RouterProvider } from '@tanstack/react-router'
import '@fontsource-variable/geist'
import '@fontsource-variable/geist-mono'
import '../styles.css'
import { ApiError } from '../api/client'
import { TooltipProvider } from '../components/Tooltip'
import { adoptLinkToken } from '../lib/local'
import { makeLocalRouter } from './router'

await adoptLinkToken()

const root = document.getElementById('root')
if (!root) throw new Error('No root element found')

const queryClient = new QueryClient({
  defaultOptions: {
    queries: {
      retry: (count, error) => !(error instanceof ApiError && error.status < 500) && count < 2,
      refetchOnWindowFocus: false,
    },
  },
})

ReactDOM.createRoot(root).render(
  <React.StrictMode>
    <QueryClientProvider client={queryClient}>
      <TooltipProvider>
        <RouterProvider router={makeLocalRouter(queryClient)} />
      </TooltipProvider>
    </QueryClientProvider>
  </React.StrictMode>,
)
