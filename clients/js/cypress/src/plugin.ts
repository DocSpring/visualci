// The Node side: queues each `cy.visualciScreenshot` and uploads them with the `visualci` CLI when the run ends.
// In `cypress.config.js`:
//
//   import { visualci } from '@visualci-com/cypress/plugin'
//
//   export default defineConfig({
//     e2e: { setupNodeEvents: (on, config) => visualci(on, config) },
//   })
//
// Cypress keeps one handler per event, so a config that already handles `before:run` or `after:run` calls
// `visualciBeforeRun()` and `visualciAfterRun()` from its own handlers instead.

import { platformFor, queue, reset, upload } from '@visualci-com/core'

export interface QueueRequest {
  name: string
  path: string
  threshold?: number
  platform?: string
  browser: string
}

/** Queue one screenshot Cypress saved (the `visualci:queue` task). */
export function queueScreenshot(request: QueueRequest): null {
  const { name, path, threshold, platform, browser } = request
  if (!path) throw new Error(`visualci: Cypress saved no file for ${name}`)
  queue({ name, threshold, platform: platform ?? platformFor(browser) }, path)
  return null
}

/** Empty the run's snapshot folder, so a snapshot an earlier run took isn't sent again. */
export function visualciBeforeRun(): void {
  reset()
}

/** Upload what the run queued and finalize it (this shard, with VISUALCI_SHARD). */
export function visualciAfterRun(): void {
  upload()
}

/** Register VisualCI's task and run events. Returns the config, for `setupNodeEvents` to return. */
export function visualci(on: Cypress.PluginEvents, config: Cypress.PluginConfigOptions): Cypress.PluginConfigOptions {
  on('task', { 'visualci:queue': queueScreenshot })
  on('before:run', visualciBeforeRun)
  on('after:run', visualciAfterRun)
  return config
}
