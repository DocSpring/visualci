import { afterEach, describe, expect, it } from 'vitest'
import { cleanup, render, screen } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { lastSlackPost, ReviewReminders } from '../components/ReviewReminders'

afterEach(cleanup)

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

function view(on: boolean) {
  const client = new QueryClient()
  const slack = { url_ends_with: 'abcd', last_delivery: null }
  return render(
    <QueryClientProvider client={client}>
      <ReviewReminders org="acme" project="web" on={on} slack={slack} />
    </QueryClientProvider>,
  )
}

describe('the review reminders section', () => {
  it('shows the Slack webhook set, by its last four characters', () => {
    view(true)
    expect(screen.getByText('Slack webhook').nextElementSibling?.textContent).toBe('ends in abcd')
    expect(screen.queryByText('Reminders are off: nothing is posted.')).toBeNull()
    expect(screen.getByLabelText('Slack incoming webhook URL').matches(':disabled')).toBe(false)
  })

  it('turns the Slack form off while reminders are off, and says why', () => {
    view(false)
    expect(screen.getByText('Reminders are off: nothing is posted.')).toBeTruthy()
    expect(screen.getByLabelText('Slack incoming webhook URL').matches(':disabled')).toBe(true)
    expect(screen.getByRole('button', { name: 'Replace Slack webhook' }).matches(':disabled')).toBe(true)
    expect(screen.getByRole('button', { name: 'Remove' }).matches(':disabled')).toBe(true)
    expect(screen.getByRole('checkbox').matches(':disabled')).toBe(false)
  })
})
