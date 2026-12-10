import { LOCAL, REPORT, localToken } from '../lib/local'
import { reportRead } from '../lib/report'

export type HttpMethod = 'GET' | 'POST' | 'PUT' | 'PATCH' | 'DELETE'

/** A non-2xx answer. `message` is the server's `description` when it sent one. */
export class ApiError extends Error {
  readonly status: number
  readonly code: string | null

  constructor(status: number, message: string, code: string | null) {
    super(message)
    this.name = 'ApiError'
    this.status = status
    this.code = code
  }
}

async function errorFrom(res: Response): Promise<ApiError> {
  let message = `Request failed (${res.status})`
  let code: string | null = null
  try {
    const body: unknown = await res.json()
    if (body && typeof body === 'object') {
      const b = body as Record<string, unknown>
      if (typeof b.error === 'string') code = b.error
      const text = b.description ?? b.message ?? b.error
      if (typeof text === 'string' && text) message = text
    }
  } catch {
    // Not JSON: keep the status line.
  }
  return new ApiError(res.status, message, code)
}

/**
 * The headers of a request. A change carries the session's CSRF token from the `XSRF-TOKEN` cookie: browsers send
 * `Sec-Fetch-Site`, which the server checks first, only over HTTPS, so over plain HTTP (a preview) the token is the
 * only proof the request comes from the app.
 */
export function requestHeaders(method: HttpMethod, hasBody: boolean, cookies: string = document.cookie): Record<string, string> {
  // Accept: the app answers errors as JSON (with their description) only to a request that asks for it
  const headers: Record<string, string> = { Accept: 'application/json' }
  if (hasBody) headers['Content-Type'] = 'application/json'
  if (LOCAL) {
    // `visualci review`'s server takes the link's token in a header, never a cookie, and no cookie from another
    // server on 127.0.0.1 goes with it
    const token = localToken()
    if (token) headers.Authorization = `Bearer ${token}`
    return headers
  }
  if (method !== 'GET') {
    const token = cookieValue(cookies, 'XSRF-TOKEN')
    if (token) headers['X-XSRF-TOKEN'] = token
  }
  return headers
}

function cookieValue(cookies: string, name: string): string | null {
  for (const part of cookies.split(';')) {
    const [key, ...rest] = part.trim().split('=')
    if (key === name) {
      try {
        return decodeURIComponent(rest.join('='))
      } catch {
        return null
      }
    }
  }
  return null
}

/** How long after the page opened its early reads (index.html) are still taken: later, a read asks again. */
const EARLY_FOR_MS = 30_000

/** The answer index.html started for this read as the page opened, if there is one: each is taken once (sc-11292). */
type EarlyReads = { at: number; reads: Record<string, Promise<Response | null>>; taken?: boolean }
export function early(path: string, holder: { __vciEarly?: EarlyReads } = window as never): Promise<Response | null> | null {
  const e = holder.__vciEarly
  const read = e?.reads[path]
  if (!e || !read) return null
  delete e.reads[path]
  if (Date.now() - e.at >= EARLY_FOR_MS) return null
  e.taken = true
  return read
}

/** When the server read what the page took from its early reads (they started as the page opened), if it took any. */
export function earlyReadsAt(holder: { __vciEarly?: EarlyReads } = window as never): number | undefined {
  const e = holder.__vciEarly
  return e?.taken ? e.at : undefined
}

export async function request<T>(method: HttpMethod, path: string, body?: unknown): Promise<T> {
  if (REPORT) return reportRead<T>(method, path)
  let res: Response
  try {
    const started = method === 'GET' && body === undefined ? early(path) : null
    res = (started && (await started.catch(() => null))) || await fetch(path, {
      method,
      headers: requestHeaders(method, body !== undefined),
      credentials: 'same-origin',
      body: body === undefined ? undefined : JSON.stringify(body),
    })
  } catch {
    // The browser's own message ("Failed to fetch", "NetworkError when attempting to fetch resource") means nothing to
    // a person.
    throw new Error("Couldn't reach VisualCI. Check your connection and try again.")
  }
  if (!res.ok) throw await errorFrom(res)
  const text = await res.text()
  return (text ? JSON.parse(text) : undefined) as T
}

export const get = <T>(path: string) => request<T>('GET', path)
export const post = <T>(path: string, body: unknown = {}) => request<T>('POST', path, body)
export const patch = <T>(path: string, body: unknown) => request<T>('PATCH', path, body)
export const del = <T = unknown>(path: string, body?: unknown) => request<T>('DELETE', path, body)

export function errorMessage(e: unknown): string {
  if (e instanceof Error) return e.message
  return 'Something went wrong'
}
