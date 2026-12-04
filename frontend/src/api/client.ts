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

export async function request<T>(method: HttpMethod, path: string, body?: unknown): Promise<T> {
  let res: Response
  try {
    res = await fetch(path, {
      method,
      // Accept: the app answers errors as JSON (with their description) only to a request that asks for it
      headers: body === undefined ? { Accept: 'application/json' } : { Accept: 'application/json', 'Content-Type': 'application/json' },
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
