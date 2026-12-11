import { test } from '../../src/index.js'

test('a page with a masked clock', async ({ page, visualci }) => {
  await page.setContent('<h1>Sign up</h1><p class="clock">12:00:01</p>')
  await visualci.screenshot('signup/form', { mask: ['.clock'], threshold: 0.1 })
})
