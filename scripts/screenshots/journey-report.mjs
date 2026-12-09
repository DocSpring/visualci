// What the journeys send to VisualCI (scripts/journeys/run.sh): every step's screenshot, and each failed journey as a
// failed snapshot, the entry `visualci fail` sends. A failed journey then fails the build, with its error, instead of
// adding a screenshot of wherever it stopped (a blank page, 9 Dec 2026, journeys build 4256) that could be approved
// as a baseline. That last page goes to the job's artifact.
//   node journey-report.mjs --screenshots <dir> --failures <file> --status <run.sh's exit status so far>
//   (prints the manifest, JSON Lines)
import { appendFile, readdir, readFile } from 'node:fs/promises'
import { join, relative, sep } from 'node:path'
import { pathToFileURL } from 'node:url'

const PLATFORM = 'chrome-linux'

/** A failed journey's entry: `journeys/<journey>/failed`, its error naming the journey and the page it was on. */
function failureEntry(journey, error, url) {
  const message = String(error?.message ?? error).split('\n')[0]
  return { name: `journeys/${journey}/failed`, error: `Journey ${journey} failed at ${url}: ${message}`, kind: 'image', platform: PLATFORM }
}

/** Runs a journey's steps. A failure is appended to `failuresFile` (JSON Lines: run.sh's two runs share it) and
 *  returned; null when the steps passed. `url` is read after the failure, for the page it stopped on. */
export async function attempt(journey, steps, { url, failuresFile }) {
  try {
    await steps()
    return null
  } catch (error) {
    const entry = failureEntry(journey, error, url())
    await appendFile(failuresFile, `${JSON.stringify(entry)}\n`)
    return entry
  }
}

/** Playwright's errors for a connection dropped before an answer came, as against an answer that was wrong. */
const DROPPED = /\baborted\b|socket hang up|ECONNRESET|EPIPE/

/** `request()` again, once, when its connection was dropped (journeys build 4256: "apiRequestContext.post: aborted"
 *  before the server saw the request). A wrong answer is never retried, and the retry is logged. */
export async function retryDropped(what, request) {
  try {
    return await request()
  } catch (error) {
    if (!DROPPED.test(String(error?.message))) throw error
    console.log(`     ${what}: ${String(error.message).split('\n')[0]}; trying once more`)
    return request()
  }
}

/** The upload's manifest: each screenshot under `dir` as `journeys/<journey>/<step>`, then the failures. A run that
 *  failed (`status` not 0) with no journey's failure recorded stopped outside one (a crash between journeys, as on
 *  #638's first try): that is `journeys/stopped/failed`, so the build fails with the CI job. */
export async function manifest(dir, failuresFile, status = 0) {
  const shots = []
  for (const entry of await readdir(dir, { recursive: true, withFileTypes: true })) {
    if (!entry.isFile() || !entry.name.endsWith('.png')) continue
    const path = join(entry.parentPath, entry.name)
    const name = `journeys/${relative(dir, path).slice(0, -'.png'.length).split(sep).join('/')}`
    shots.push({ name, path, platform: PLATFORM })
  }
  shots.sort((a, b) => a.name.localeCompare(b.name))
  const text = await readFile(failuresFile, 'utf8').catch((e) => (e.code === 'ENOENT' ? '' : Promise.reject(e)))
  const failed = text.split('\n').filter((l) => l.trim()).map((l) => JSON.parse(l))
  if (status !== 0 && failed.length === 0) {
    const error = `The journeys stopped before they finished (exit ${status}): the job log says where`
    failed.push({ name: 'journeys/stopped/failed', error, kind: 'image', platform: PLATFORM })
  }
  return [...shots, ...failed]
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const arg = (name) => {
    const i = process.argv.indexOf(`--${name}`)
    if (i === -1) throw new Error(`--${name} is needed`)
    return process.argv[i + 1]
  }
  const entries = await manifest(arg('screenshots'), arg('failures'), Number(arg('status')))
  process.stdout.write(entries.map((e) => `${JSON.stringify(e)}\n`).join(''))
}
