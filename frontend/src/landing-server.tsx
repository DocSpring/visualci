import React from 'react'
import { renderToString } from 'react-dom/server'
import { LandingApp, makeLandingClient } from './LandingApp'

/** The landing page's HTML, for scripts/prerender.mjs. */
export function render(): string {
  return renderToString(
    <React.StrictMode>
      <LandingApp client={makeLandingClient()} />
    </React.StrictMode>,
  )
}
