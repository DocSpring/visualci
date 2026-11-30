import React from 'react'
import { renderToString } from 'react-dom/server'
import { DocsApp, makeDocsClient } from './DocsApp'
import type { DocsPageData } from './pages/DocsPage'

export { docsMarkdownPath, docsPath, docsSections } from './docs/nav'

/** One docs page's HTML, for scripts/prerender.mjs. */
export function renderDoc(page: DocsPageData): string {
  return renderToString(
    <React.StrictMode>
      <DocsApp client={makeDocsClient()} page={page} />
    </React.StrictMode>,
  )
}
