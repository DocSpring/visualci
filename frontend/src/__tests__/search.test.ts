import { describe, expect, it } from 'vitest'
import { parseSearch, stringifySearch } from '../search'

describe('search params', () => {
  it('writes a numeric-looking string without quotes', () => {
    expect(stringifySearch({ installation: '5002', page: 2 })).toBe('?installation=5002&page=2')
  })

  it('reads plain values as the decoder makes them, for validateSearch to convert', () => {
    expect(parseSearch('?installation=5002&page=2&q=pdf')).toEqual({ installation: 5002, page: 2, q: 'pdf' })
  })

  it('round-trips text', () => {
    const search = { q: 'invoices', thread: '01a23e1d-6aa7-7913-8368-8c9c6f5a61cc', mode: 'side-by-side' }
    expect(parseSearch(stringifySearch(search))).toEqual(search)
  })

  it('keeps objects and arrays structured', () => {
    const search = { filter: { state: ['changed', 'added'] } }
    expect(parseSearch(stringifySearch(search))).toEqual(search)
  })
})
