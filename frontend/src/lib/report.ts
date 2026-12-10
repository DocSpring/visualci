/** `visualci report`'s page: the local build's screens, read-only, for one run, opened from a file (sc-12046). The CLI
 * puts every answer the pages read into the page itself, as JSON in `<script id="visualci-report">`, keyed by the API
 * path, so it needs no server. */
import { ApiError } from '../api/client'

let answers: Record<string, unknown> | undefined

function data(): Record<string, unknown> {
  if (!answers) {
    const text = document.getElementById('visualci-report')?.textContent
    answers = text ? (JSON.parse(text) as Record<string, unknown>) : {}
  }
  return answers
}

/** The answer the report holds for a read of `path`; a 404 for any path it doesn't hold, and for any change. */
export function reportRead<T>(method: string, path: string): T {
  const answer = method === 'GET' ? data()[path.split('?')[0]] : undefined
  if (answer === undefined) {
    throw new ApiError(404, method === 'GET' ? 'This report has no such page.' : 'A report is read-only.', null)
  }
  return answer as T
}
