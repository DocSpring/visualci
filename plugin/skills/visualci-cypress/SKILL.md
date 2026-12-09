---
name: visualci-cypress
description: "Sends Cypress screenshots to VisualCI: taking them with cy.screenshot, turning off failure screenshots, uploading cypress/screenshots with a platform per browser and a threshold, and reviewing changes. Use when a project uses Cypress (cypress.config, cy.screenshot) and wants visual review with VisualCI. Not for Playwright or Capybara."
license: Apache-2.0
metadata:
  docs: https://visualci.com/docs/screenshots/cypress.md
---

<!-- Generated from frontend/content/docs/screenshots/cypress.md by frontend/scripts/skills.mjs. Edit the page. -->

# Cypress

Take screenshots in your tests with names:

```js
it('signup form', () => {
  cy.visit('/signup')
  cy.screenshot('signup_form', { capture: 'fullPage' })
})
```

Cypress saves them under `cypress/screenshots/<spec file>/`, and the path becomes the snapshot's name. Turn off the screenshots Cypress takes when a test fails, so they aren't sent as snapshots:

```js
// cypress.config.js
module.exports = { screenshotOnRunFailure: false }
```

Then upload after the run:

```sh
export VISUALCI_BUILD_ID=$(visualci build create)
npx --no-install cypress run --browser chrome
visualci upload --platform chromium-linux --threshold 0.1 cypress/screenshots
visualci build finalize
```

Cypress deletes `cypress/screenshots` before each run, so the directory holds only this run's screenshots.

Cypress can't hide the text cursor itself, so a focused field's blinking caret shows in one run and not the next. [Deterministic screenshots](https://visualci.com/docs/screenshots/deterministic.md#cypress) has a `stableScreenshot` command that waits for fonts and turns the caret, animations and transitions off before each screenshot, and pins the clock and randomness.

This skill is the page https://visualci.com/docs/screenshots/cypress.md. All of VisualCI's documentation: https://visualci.com/llms.txt
