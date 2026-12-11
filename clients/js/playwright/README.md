# @visualci-com/playwright

[VisualCI](https://visualci.com) for Playwright Test. A `visualci` fixture takes steady screenshots (fonts loaded, the
pointer moved aside, animations finished, the caret and scrollbars hidden, masked areas covered), and a reporter
uploads them with the `visualci` CLI when the run ends. Each change waits for a person or an agent to approve it.

```sh
npm install --save-dev @visualci-com/playwright
```

```ts
// playwright.config.ts
export default defineConfig({
  reporter: [['list'], ['@visualci-com/playwright/reporter']],
})
```

```ts
// tests/signup.spec.ts
import { test } from '@visualci-com/playwright'

test('signup form', async ({ page, visualci }) => {
  await page.goto('/signup')
  await visualci.screenshot('signup/form', { mask: ['.avatar', '[data-testid=clock]'] })
})
```

Nothing is uploaded without `VISUALCI_TOKEN`: the screenshots stay in `visualci-snapshots/`. Install the CLI and set
the token in CI, and every run's screenshots go to its build. The full guide, with sharded runs and the settings that
make screenshots repeat exactly, is at https://visualci.com/docs/screenshots/playwright/.
