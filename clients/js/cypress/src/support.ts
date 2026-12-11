// The browser side: `cy.visualciScreenshot(name)`. Import it once, in `cypress/support/e2e.js`:
//
//   import '@visualci-com/cypress/support'
//
// and register the plugin in `cypress.config.js` (`@visualci-com/cypress/plugin`), which queues each screenshot and uploads
// them when the run ends.

/// <reference types="cypress" />

import { settleImages } from '@visualci-com/core/browser'

export interface VisualCIScreenshotOptions {
  /** What to cover with a black box, so content that changes on every run isn't a change: CSS selectors. */
  mask?: string[]
  /** How different a pixel's colour must be to count, 0 to 1 (the project's setting by default). */
  threshold?: number
  /** Where it ran, with its own baseline: the browser and OS by default (`chrome-linux`). */
  platform?: string
  /** The whole page (`fullPage`, the default) or what's in the viewport. */
  capture?: 'fullPage' | 'viewport'
}

declare global {
  namespace Cypress {
    interface Chainable {
      /** Take a steady screenshot and queue it for VisualCI as `name`. */
      visualciScreenshot(name: string, options?: VisualCIScreenshotOptions): Chainable<void>
    }
  }
}

/** CSS applied while the screenshot is taken (after fonts and images, lazy ones too, have loaded): animations and transitions finished, no text cursor, no scrollbars. */
const STEADY_CSS = [
  '*, *::before, *::after { animation-duration: 0s !important; animation-delay: 0s !important;',
  'transition-duration: 0s !important; transition-delay: 0s !important; caret-color: transparent !important }',
  '::-webkit-scrollbar { display: none !important } html { scrollbar-width: none !important }',
].join(' ')
const STYLE_ID = 'visualci-steady'

Cypress.Commands.add('visualciScreenshot', (name: string, options: VisualCIScreenshotOptions = {}) => {
  let path = ''
  // Up to 10 s for the images, past Cypress's 4 s default for a command
  cy.document({ log: false }).then({ timeout: 20_000 }, async (doc) => {
    await doc.fonts.ready
    await settleImages(10_000, doc)
    if (!doc.getElementById(STYLE_ID)) {
      const style = doc.createElement('style')
      style.id = STYLE_ID
      style.textContent = STEADY_CSS
      doc.head.appendChild(style)
    }
  })
  const settings: Partial<Cypress.ScreenshotOptions> = {
    capture: options.capture ?? 'fullPage',
    blackout: options.mask ?? [],
    overwrite: true,
    onAfterScreenshot: (_el, props) => {
      path = props.path
    },
  }
  cy.screenshot(name, settings).then(() =>
    cy.task(
      'visualci:queue',
      { name, path, threshold: options.threshold, platform: options.platform, browser: Cypress.browser.name },
      { log: false },
    ),
  )
  cy.document({ log: false }).then((doc) => doc.getElementById(STYLE_ID)?.remove())
})
