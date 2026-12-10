import { describe, expect, it } from 'vitest'
import { changeRequestWords } from '../lib/forges'

describe('changeRequestWords', () => {
  it('says merge request for a GitLab project, by name or label', () => {
    expect(changeRequestWords('gitlab').many).toBe('merge requests')
    expect(changeRequestWords('GitLab').short).toBe('MR')
  })

  it('says pull request for GitHub and for a project without a forge', () => {
    expect(changeRequestWords('github').One).toBe('Pull request')
    expect(changeRequestWords(null).one).toBe('pull request')
  })
})
