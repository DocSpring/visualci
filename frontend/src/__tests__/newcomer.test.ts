import plugin from '../../setup-preload.ts?raw'
import { afterEach, describe, expect, it } from 'vitest'
import { isSetUp, markSetUp, SET_UP_KEY } from '../lib/newcomer'

// The flag that stops index.html preloading the setup checklist (setup-preload.ts) for anyone but a newcomer
describe('the set-up flag', () => {
  afterEach(() => localStorage.clear())

  it('is the key the preload script in index.html reads', () => {
    expect(plugin).toContain(`const KEY = '${SET_UP_KEY}'`)
  })

  it('is set once an org page or project page has seen a project or a build', () => {
    expect(isSetUp()).toBe(false)
    markSetUp()
    expect(localStorage.getItem(SET_UP_KEY)).toBe('1')
    expect(isSetUp()).toBe(true)
  })
})

