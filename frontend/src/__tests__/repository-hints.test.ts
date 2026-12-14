import { describe, expect, it } from 'vitest'
import { tokenPlaceholder } from '../lib/repositoryHints'

describe("the access token's placeholder", () => {
  it("shows a GitLab token's form for a GitLab project, by its address or its forge", () => {
    expect(tokenPlaceholder('https://gitlab.acme.test/acme/web', { forge: null })).toBe('glpat-…')
    expect(tokenPlaceholder('https://code.acme.test/acme/web', { forge: 'gitlab' })).toBe('glpat-…')
  })

  it('names a Forgejo token for a Forgejo project, never GitLab', () => {
    expect(tokenPlaceholder('https://git.acme.test/acme/web', { forge: 'forgejo' })).toBe('A Forgejo access token')
  })
})
