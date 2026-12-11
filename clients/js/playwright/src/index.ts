// VisualCI for Playwright Test: a `visualci` fixture that takes steady screenshots and queues them, and a reporter
// (`@visualci-com/playwright/reporter`) that uploads them with the `visualci` CLI when the run ends.
//
//   import { test } from '@visualci-com/playwright'
//
//   test('signup form', async ({ page, visualci }) => {
//     await page.goto('/signup')
//     await visualci.screenshot('signup/form', { mask: ['.avatar'] })
//   })

import { platformFor } from '@visualci-com/core'
import { test as base, expect } from '@playwright/test'
import { screenshot, type ScreenshotOptions } from './screenshot.js'

export { screenshot, stabilize, STEADY_CHROMIUM_ARGS } from './screenshot.js'
export type { ScreenshotOptions, StabilizeOptions } from './screenshot.js'
export { expect }

export interface VisualCI {
  /**
   * Take a steady screenshot of the test's page and queue it as `name`. Its platform is the Playwright project's name
   * and the OS (`chromium-linux`, `mobile-safari-linux`), so each project has its own baseline.
   */
  screenshot(name: string, options?: ScreenshotOptions): Promise<string>
}

export const test = base.extend<{ visualci: VisualCI }>({
  visualci: async ({ page, browserName }, use, testInfo) => {
    const platform = platformFor(testInfo.project.name || browserName)
    await use({ screenshot: (name, options = {}) => screenshot(page, name, { platform, ...options }) })
  },
})
