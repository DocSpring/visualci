# @visualci/cypress

[VisualCI](https://visualci.com) for Cypress. `cy.visualciScreenshot(name)` takes a steady screenshot (fonts loaded,
animations and transitions finished, the caret and scrollbars hidden, masked areas covered), and a plugin uploads them
with the `visualci` CLI when the run ends. Each change waits for a person or an agent to approve it.

```sh
npm install --save-dev @visualci/cypress
```

```js
// cypress.config.js
import { defineConfig } from 'cypress'
import { visualci } from '@visualci/cypress/plugin'

export default defineConfig({
  e2e: { setupNodeEvents: (on, config) => visualci(on, config) },
})
```

```js
// cypress/support/e2e.js
import '@visualci/cypress/support'

// cypress/e2e/signup.cy.js
it('signup form', () => {
  cy.visit('/signup')
  cy.visualciScreenshot('signup/form', { mask: ['.avatar'] })
})
```

Nothing is uploaded without `VISUALCI_TOKEN`: the screenshots stay in `visualci-snapshots/`. The full guide is at
https://visualci.com/docs/screenshots/cypress/.
