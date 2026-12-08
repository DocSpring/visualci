import { describe, expect, it } from 'vitest'
import { lastDelivery } from './ProjectWebhook'

const base = { event: 'build.completed', attempts: 1, response_status: 200, error: null, at: new Date().toISOString(), sent_at: null }

describe('lastDelivery', () => {
  it('says plainly what happened to the last delivery', () => {
    const sent = lastDelivery({ ...base, state: 'sent' })
    expect(sent.failed).toBe(false)
    expect(sent.text).toMatch(/^Delivered: build\.completed, HTTP 200, /)
    expect(lastDelivery({ ...base, state: 'pending', attempts: 2, response_status: 500 })).toEqual({
      text: 'Not accepted yet: build.completed, HTTP 500. Tried 2 of 5 times; trying again soon.',
      failed: true,
    })
    const failed = lastDelivery({ ...base, state: 'failed', attempts: 5, response_status: null, error: 'connection refused' })
    expect(failed.failed).toBe(true)
    expect(failed.text).toMatch(/^Failed: build\.completed, connection refused after 5 attempts, .*VisualCI stopped trying it\.$/)
    expect(lastDelivery({ ...base, state: 'skipped' }).text).toBe('Not sent: build.completed, the webhook was removed.')
  })
})
