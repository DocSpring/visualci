---
name: visualci-cypress
description: "Sends Cypress screenshots to VisualCI with the @visualci-com/cypress package (cy.visualciScreenshot with masks, and a plugin that uploads when the run ends), or with cy.screenshot and the CLI; a platform per browser and reviewing changes. Use when a project uses Cypress (cypress.config, cy.screenshot) and wants visual review with VisualCI. Not for Playwright or Capybara."
license: Apache-2.0
metadata:
  docs: https://visualci.com/docs/screenshots/cypress.md
---

<!-- Generated from frontend/content/docs/screenshots/cypress.md by frontend/scripts/skills.mjs. Edit the page. -->

# Cypress

Install `@visualci-com/cypress` and register its plugin:

```sh
npm install --save-dev @visualci-com/cypress
```

```js
// cypress.config.js
import { defineConfig } from 'cypress'
import { visualci } from '@visualci-com/cypress/plugin'

export default defineConfig({
  screenshotOnRunFailure: false,
  e2e: { setupNodeEvents: (on, config) => visualci(on, config) },
})
```

Load the command in the support file, then take each screenshot with it:

```js
// cypress/support/e2e.js
import '@visualci-com/cypress/support'
```

```js
it('signup form', () => {
  cy.visit('/signup')
  cy.visualciScreenshot('signup/form', { mask: ['.avatar', '[data-cy=clock]'] })
})
```

`cy.visualciScreenshot` waits for the page's fonts and images (lazy ones too), finishes animations and transitions, hides the text cursor and scrollbars, and covers each `mask` selector with a black box. It takes the whole page; pass `capture: 'viewport'` for the viewport. Each browser is its own platform (`chrome-linux`, `electron-linux`), with its own baseline.

Then it takes screenshots until two in a row match, and sends the steady one. The second comes at once. While they differ, it waits 100, 250, then 500 ms before each next one. A page still loading settles within that, and its snapshot's meta says how many it took. One that never settles is sent marked unstable, for someone to check. The second screenshot adds one screenshot's time to each snapshot. On a large suite, `settle: false` takes one screenshot.

The plugin uploads the run's screenshots with the [CLI](https://visualci.com/docs/quick-start.md) when the run ends. In CI, set `VISUALCI_TOKEN` and create the build first:

```sh
export VISUALCI_BUILD_ID=$(visualci build create)
npx --no-install cypress run --browser chrome
```

Without `VISUALCI_BUILD_ID`, a run with `VISUALCI_TOKEN` makes a [local build](https://visualci.com/docs/local-runs.md). Without a token nothing is sent, and the screenshots stay in `visualci-snapshots/`. A failed upload (no CLI, a bad token) is a warning: the tests' result stands. With parallel machines, create the build with `--shards N` and set `VISUALCI_SHARD` (from 0) on each.

Cypress keeps one handler per event, so a config that already handles `before:run` or `after:run` registers the task itself and calls `visualciBeforeRun()` and `visualciAfterRun()` from its own handlers:

```js
import { queueScreenshot, visualciAfterRun, visualciBeforeRun } from '@visualci-com/cypress/plugin'

on('task', { 'visualci:queue': queueScreenshot })
on('after:run', async (results) => {
  await myReport(results)
  visualciAfterRun()
})
```

[Deterministic screenshots](https://visualci.com/docs/screenshots/deterministic.md#cypress) pins the clock, randomness and network, and launches the browser with the flags that make screenshots repeat exactly.

### Without the package

Take screenshots with `cy.screenshot('signup_form', { capture: 'fullPage' })`. Cypress saves them under `cypress/screenshots/<spec file>/`, and the path becomes the snapshot's name. Turn off failure screenshots (`screenshotOnRunFailure: false`), so they aren't sent as snapshots, and upload after the run:

```sh
export VISUALCI_BUILD_ID=$(visualci build create)
npx --no-install cypress run --browser chrome
visualci upload --platform chromium-linux --threshold 0.1 cypress/screenshots
visualci build finalize
```

This skill is the page https://visualci.com/docs/screenshots/cypress.md. All of VisualCI's documentation: https://visualci.com/llms.txt
