// The project the package's test runs: the fixture and the reporter, as a user's suite uses them.
import { defineConfig } from '@playwright/test'

export default defineConfig({
  testDir: '.',
  testMatch: 'page.spec.ts',
  reporter: [['../../src/reporter.ts']],
  projects: [{ name: 'chromium', use: { browserName: 'chromium', viewport: { width: 400, height: 300 } } }],
})
