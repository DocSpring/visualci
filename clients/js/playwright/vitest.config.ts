import { defineConfig } from 'vitest/config'

// test/e2e is a Playwright Test project that test/playwright.test.ts runs, not Vitest's.
export default defineConfig({ test: { include: ['test/*.test.ts'], testTimeout: 60_000 } })
