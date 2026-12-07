import { describe, expect, it } from 'vitest'
import { reporting } from '../lib/errors'

describe('reporting', () => {
  it('reports only from a production build on the production app host', () => {
    expect(reporting(true, 'app.visualci.com', 'https://app.visualci.com')).toBe(true)
    expect(reporting(false, 'app.visualci.com', 'https://app.visualci.com')).toBe(false)
    expect(reporting(true, 'localhost:5173', 'https://app.visualci.com')).toBe(false)
    expect(reporting(true, 'docspring-dev.hs:5180', 'https://app.visualci.com')).toBe(false)
    expect(reporting(true, 'app.visualci.com', 'not a url')).toBe(false)
  })
})
