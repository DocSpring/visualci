import { afterEach, describe, expect, it, vi } from 'vitest'
import { trackCreateFormOpened, trackPromptCopied } from '../lib/track'

const post = vi.hoisted(() => vi.fn(() => Promise.resolve({})))
vi.mock('../api/client', () => ({ post }))

describe('trackCreateFormOpened', () => {
  afterEach(() => {
    delete (window as { plausible?: unknown }).plausible
    post.mockClear()
  })

  it('sends one event with where the form was opened from', () => {
    const plausible = vi.fn()
    ;(window as { plausible?: unknown }).plausible = plausible
    trackCreateFormOpened('settings')
    expect(plausible).toHaveBeenCalledExactlyOnceWith('Create form opened', { props: { source: 'settings' } })
    expect(post).toHaveBeenCalledExactlyOnceWith('/api/ui/me/create-form-opened')
  })

  it('still tells the server where Plausible is not loaded, and a refused post is never in the way', async () => {
    post.mockReturnValueOnce(Promise.reject(new Error('offline')))
    expect(() => trackCreateFormOpened('checklist')).not.toThrow()
    expect(post).toHaveBeenCalledExactlyOnceWith('/api/ui/me/create-form-opened')
    await Promise.resolve()
  })
})

describe('trackPromptCopied', () => {
  it('tells the server, and a refused post is never in the way', async () => {
    post.mockClear()
    post.mockReturnValueOnce(Promise.reject(new Error('offline')))
    expect(() => trackPromptCopied()).not.toThrow()
    expect(post).toHaveBeenCalledExactlyOnceWith('/api/ui/me/prompt-copied')
    await Promise.resolve()
  })
})
