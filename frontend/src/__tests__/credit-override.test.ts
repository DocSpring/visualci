import { describe, expect, it } from 'vitest'
import { calendarDate, overrideLine } from '../lib/credits'

describe('a credit override on the billing page', () => {
  it('says the credits, the last day (UTC) and what comes after', () => {
    expect(calendarDate('2027-06-01')).toBe('1 Jun 2027')
    expect(overrideLine({ credits: 3_000_000, until: '2027-06-01', label: 'Open source sponsorship' }, 25_000)).toBe(
      'Open source sponsorship: 3,000,000 a month until 1 Jun 2027, then 25,000.',
    )
  })

  it('says no end date when it has none', () => {
    expect(overrideLine({ credits: 3_000_000, until: null, label: 'Open source sponsorship' }, 25_000)).toBe(
      'Open source sponsorship: 3,000,000 a month.',
    )
  })
})
