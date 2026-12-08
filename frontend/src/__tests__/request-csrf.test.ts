import { afterEach, describe, expect, it, vi } from 'vitest'
import { post, requestHeaders } from '../api/client'

// Over plain HTTP (a preview) browsers send no Sec-Fetch-Site, so the server checks the CSRF token: every change the
// app sends carries the XSRF-TOKEN cookie back in X-XSRF-TOKEN ("Download images" failed with "CSRF token mismatch").
describe('the CSRF token', () => {
  afterEach(() => {
    vi.unstubAllGlobals()
    document.cookie = 'XSRF-TOKEN=; expires=Thu, 01 Jan 1970 00:00:00 GMT; path=/'
  })

  it('goes with a change, decoded from its cookie', () => {
    const cookies = 'visualci_signed_in=1; XSRF-TOKEN=eyJpdiI6IkFi%3D%3D; other=x'
    expect(requestHeaders('POST', true, cookies)['X-XSRF-TOKEN']).toBe('eyJpdiI6IkFi==')
    expect(requestHeaders('DELETE', false, cookies)['X-XSRF-TOKEN']).toBe('eyJpdiI6IkFi==')
  })

  it('stays off reads, and off requests when there is no cookie yet', () => {
    expect(requestHeaders('GET', false, 'XSRF-TOKEN=abc')).toEqual({ Accept: 'application/json' })
    expect(requestHeaders('POST', true, 'other=x')).toEqual({ Accept: 'application/json', 'Content-Type': 'application/json' })
  })

  it("is sent with the build's download request", async () => {
    document.cookie = 'XSRF-TOKEN=token%3D%3D; path=/'
    const fetch = vi.fn(async () => new Response('{"id":"d1","state":"ready","url":"/x.tar.zst"}', { status: 200 }))
    vi.stubGlobal('fetch', fetch)
    await post('/api/ui/acme/pdfs/builds/3/downloads', { state: 'changed' })
    const [, init] = fetch.mock.calls[0] as unknown as [string, RequestInit]
    expect((init.headers as Record<string, string>)['X-XSRF-TOKEN']).toBe('token==')
  })
})
