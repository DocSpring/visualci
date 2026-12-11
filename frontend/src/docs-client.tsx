import React from 'react'
import { createRoot, hydrateRoot } from 'react-dom/client'
import '@fontsource-variable/geist'
import '@fontsource-variable/geist-mono'
import '@visualci-com/gallery/gallery.css'
import './styles.css'
import { DocsApp, makeDocsClient } from './DocsApp'
import type { DocsPageData } from './pages/DocsPage'

const root = document.getElementById('root')
const data = document.getElementById('docs-data')
if (!root || !data?.textContent) throw new Error('No docs page to hydrate')
const page = JSON.parse(data.textContent) as DocsPageData

hydrateRoot(
  root,
  <React.StrictMode>
    <DocsApp client={makeDocsClient()} page={page} />
  </React.StrictMode>,
)

// /screenshots/: the shared gallery library brings the prerendered gallery to life (switches, tabs, the full-size view).
const gallery = document.getElementById('screenshot-gallery')
if (gallery) void import('@visualci-com/gallery').then(({ hydrate }) => hydrate(gallery))

// A page with a tool in it (/tools/compare-pdfs/): its code loads only there.
const tool = document.getElementById('compare-pdfs')
if (tool) {
  void import('./tools/ComparePdfs').then(({ ComparePdfs }) => {
    createRoot(tool).render(
      <React.StrictMode>
        <ComparePdfs />
      </React.StrictMode>,
    )
  })
}
