import { describe, expect, it } from 'vitest'
import current from '../../public/integrations.svg?raw'
import { sprite } from '../../scripts/integrations-sprite.mjs'

describe('integrations sprite', () => {
  it('public/integrations.svg has every logo the landing page names', () => {
    expect(current, 'out of date: run `node scripts/integrations-sprite.mjs` in frontend and commit it').toBe(sprite())
  })
})
