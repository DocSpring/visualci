import React from 'react'
import ReactDOM from 'react-dom/client'
import { QueryCache, QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { RouterProvider } from '@tanstack/react-router'
import '@fontsource-variable/geist'
import '@fontsource-variable/geist-mono'
import './styles.css'
import { ApiError } from './api/client'
import { keys } from './api/hooks'
import { makeRouter } from './router'
import { rootErrorHandlers, startErrorReporting } from './lib/errors'
import { TooltipProvider } from './components/Tooltip'
import { registerShellWorker } from './lib/shellWorker'
import { guardTranslatedDom } from './lib/translatedDom'
import { reloadIfStale } from './components/QueryState'

startErrorReporting()
registerShellWorker()
// A lazy chunk that fails to load: the page may be from an earlier build
addEventListener('vite:preloadError', reloadIfStale)

const root = document.getElementById('root')
if (!root) throw new Error('No root element found')

const queryClient: QueryClient = new QueryClient({
  queryCache: new QueryCache({
    // Reads answer 404 for things a user can't see, so a 401 means the session ended: show the sign-in prompt.
    onError: (error, query) => {
      if (error instanceof ApiError && error.status === 401 && query.queryKey[0] !== 'me') {
        queryClient.setQueryData(keys.me, null)
      }
    },
  }),
  defaultOptions: {
    queries: {
      retry: (count, error) =>
        !(error instanceof ApiError && error.status < 500 && error.status !== 429) && count < 2,
      refetchOnWindowFocus: false,
    },
  },
})

const router = makeRouter(queryClient)

guardTranslatedDom()
ReactDOM.createRoot(root, rootErrorHandlers).render(
  <React.StrictMode>
    <QueryClientProvider client={queryClient}>
      <TooltipProvider>
        <RouterProvider router={router} />
      </TooltipProvider>
    </QueryClientProvider>
  </React.StrictMode>,
)
