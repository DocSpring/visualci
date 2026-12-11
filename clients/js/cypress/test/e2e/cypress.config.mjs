// The project the package's end-to-end check runs (pnpm e2e): the command and the plugin, as a user's suite uses them.
import { defineConfig } from 'cypress'
import { visualci } from '../../dist/plugin.js'

export default defineConfig({
  screenshotOnRunFailure: false,
  video: false,
  e2e: {
    supportFile: 'cypress/support/e2e.js',
    specPattern: 'cypress/e2e/*.cy.js',
    setupNodeEvents: (on, config) => visualci(on, config),
  },
})
