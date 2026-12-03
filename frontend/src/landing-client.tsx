import React from 'react'
import { hydrateRoot } from 'react-dom/client'
import '@fontsource-variable/geist'
import '@fontsource-variable/geist-mono'
import './styles.css'
import { LandingApp, makeLandingClient } from './LandingApp'

const root = document.getElementById('root')
if (!root) throw new Error('No root element found')

hydrateRoot(
  root,
  <React.StrictMode>
    <LandingApp client={makeLandingClient()} />
  </React.StrictMode>,
)
