import { describe, expect, it } from 'vitest'
import { lastSlackPost } from '../components/ReviewReminders'

const base = {
  event: 'slack.review_waiting',
  attempts: 1,
  response_status: null,
  error: null,
  at: new Date().toISOString(),
  sent_at: null,
}

describe('the last review reminder posted to Slack', () => {
  it('says a post Slack refused is tried again, and one that failed stopped', () => {
    expect(lastSlackPost({ ...base, state: 'pending', response_status: 404 })).toEqual({
      text: "Slack hasn't taken it yet (HTTP 404). Tried 1 of 5 times; trying again soon.",
      failed: true,
    })
    expect(lastSlackPost({ ...base, state: 'failed', attempts: 5, error: 'timed out' }).text).toMatch(
      /^Failed: timed out after 5 attempts, .*\. Check the URL in Slack\.$/,
    )
  })

  it('says a removed webhook skipped it, without calling that a failure', () => {
    expect(lastSlackPost({ ...base, state: 'skipped' })).toEqual({
      text: 'Not posted: the Slack webhook was removed.',
      failed: false,
    })
  })
})
