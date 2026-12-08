import { describe, expect, it } from 'vitest'
import { lastDelivery } from './ProjectWebhook'

const base = { event: 'build.waiting', attempts: 1, response_status: 200, error: null, at: new Date().toISOString(), sent_at: null }

describe('lastDelivery', () => {
  it('says what happened to the last delivery', () => {
    expect(lastDelivery({ ...base, state: 'sent' })).toMatch(/^build\.waiting, delivered .* \(HTTP 200\)$/)
    expect(lastDelivery({ ...base, state: 'pending', attempts: 2, response_status: 500 })).toBe(
      'build.waiting, not accepted yet (HTTP 500): tried 2 of 5 times, trying again soon',
    )
    expect(lastDelivery({ ...base, state: 'failed', attempts: 5, error: 'HTTP 404' })).toBe(
      'build.waiting, failed after 5 attempts: HTTP 404',
    )
    expect(lastDelivery({ ...base, state: 'skipped', error: null })).toBe('build.waiting, not sent: the webhook was removed')
  })
})
