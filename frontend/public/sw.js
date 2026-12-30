// The app's shell, from the browser (sc-11292). Every app page is the same index.html, and from far away fetching it
// costs a whole round trip before anything starts (about 330 ms from New Zealand). This worker answers a navigation to
// an app page with the copy it kept, at once, and fetches the page again meanwhile to keep that copy current. The
// page's early reads (index.html) then start straight away.
//
// It only answers paths whose first segment it has seen the server answer with the shell (`x-visualci-shell`), and
// never the server's own segments (SERVER), so a sign-in, OAuth or API page is never mistaken for one. When the server
// answers a kept path with a redirect or another page (an organization's old slug now redirects), the worker stops
// answering that segment and loads the page again from the server; a later shell for it turns it back on. When the
// server's shell names another build than the copy it answered with (a release since the last visit), it loads the
// page again too, so a returning visitor never works in an old release: a stranger run on 14 Dec 2026 came back after three days
// and was shown the setup steps from three days before. An error (a 5xx during a rollout, no network) changes
// nothing. API reads, assets and streams never come here: it handles
// navigations only.
//
// Kill switch: set ENABLED to false and deploy. Each browser then drops its copy and unregisters the worker at its
// next visit (the server sends sw.js with no-cache, so browsers check it on every navigation).

const ENABLED = true
const CACHE = 'vci-shell-v1'
const SHELL = '/__vci/shell'
const SEGMENTS = '/__vci/segments'
// First segments that are always the server's (sign-in and its callbacks, OAuth, the API, galleries): never learned
// (app/tests/app_shell.rs fails when a server route's segment is missing here)
const SERVER = ['.well-known', '_workflow', 'api', 'assets', 'auth', 'badge', 'cli', 'g', 'github', 'internal', 'login', 'logout',
  'mcp', 'metrics', 'oauth', 'renders', 'status', 'up', 'v1', 'webhooks']

self.addEventListener('install', () => self.skipWaiting())

self.addEventListener('activate', (event) => {
  event.waitUntil(ENABLED ? on() : off())
})

async function on() {
  // Copies an earlier worker kept under another name
  for (const name of await caches.keys()) {
    if (name.startsWith('vci-shell-') && name !== CACHE) await caches.delete(name)
  }
  // The server's answer starts while the worker wakes, so a cold start never delays a page the worker doesn't answer
  if (self.registration.navigationPreload) await self.registration.navigationPreload.enable()
  await self.clients.claim()
}

async function off() {
  for (const name of await caches.keys()) {
    if (name.startsWith('vci-shell-')) await caches.delete(name)
  }
  await self.registration.unregister()
}

self.addEventListener('fetch', (event) => {
  const request = event.request
  if (!ENABLED || request.mode !== 'navigate' || request.method !== 'GET') return
  event.respondWith(navigate(event))
})

const firstSegment = (url) => {
  const segment = new URL(url).pathname.split('/').filter(Boolean)[0] || ''
  return SERVER.includes(segment) ? '' : segment
}

async function segments(cache) {
  const kept = await cache.match(SEGMENTS)
  return kept ? kept.json() : {}
}

/** What the server's answer says about its path: the shell (true), another page or a redirect (false), or nothing
 * (undefined: an error, a 404 for a file-like path, a challenge, a rate limit). */
function verdict(response) {
  if (response.type === 'opaqueredirect') return false
  if (!response.ok || response.type !== 'basic') return undefined
  return response.headers.get('x-visualci-shell') === '1'
}

// Changes to the segments, one at a time: two navigations at once would each write over the other's
let writing = Promise.resolve()

/** Keep what the server answered: the shell's copy, and whether the segment is the app's. Returns the verdict. */
async function learn(segment, response) {
  const shell = verdict(response)
  const cache = await caches.open(CACHE)
  if (shell) await cache.put(SHELL, response.clone())
  if (segment && shell !== undefined) {
    writing = writing
      .then(async () => {
        const known = await segments(cache)
        if (known[segment] === shell) return
        known[segment] = shell
        await cache.put(SEGMENTS, new Response(JSON.stringify(known), { headers: { 'content-type': 'application/json' } }))
      })
      .catch(() => {})
    await writing
  }
  return shell
}

/** The build a shell is: its entry script (`/assets/main-<hash>.js`), as frontend/src/lib/staleBuild.ts reads it. */
const buildOf = (html) => /\/assets\/main-[\w-]+\.js/.exec(html)?.[0] ?? null

async function navigate(event) {
  const request = event.request
  const segment = firstSegment(request.url)
  const network = Promise.resolve(event.preloadResponse).then((preloaded) => preloaded || fetch(request))
  // Cloned before the page reads the body
  const update = network.then((response) => learn(segment, response.clone()))
  const cache = await caches.open(CACHE)
  const kept = segment && (await segments(cache))[segment] === true ? await cache.match(SHELL) : undefined
  if (!kept) {
    event.waitUntil(update.catch(() => {}))
    return network
  }
  // Which build each shell is, read before the page takes the body
  const keptBuild = kept.clone().text().then(buildOf)
  const newBuild = network.then((response) => response.clone().text()).then(buildOf, () => null)
  event.waitUntil(
    update
      .then(async (shell) => {
        if (shell === undefined) return
        // The same build: the copy was current. Compared by build, never by the whole page, so anything a shell might
        // gain per request (a nonce, a token) can't reload every page, and the reload again, for ever. A page that
        // names no build (a dev server) never reloads.
        if (shell === true) {
          const [was, now] = await Promise.all([keptBuild, newBuild])
          if (!was || !now || was === now) return
        }
        // The server answers this path with something else now, or with a newer shell: load it from there. The page
        // may not be open yet.
        let client = await self.clients.get(event.resultingClientId)
        if (!client) {
          await new Promise((done) => setTimeout(done, 500))
          client = await self.clients.get(event.resultingClientId)
        }
        if (client) await client.navigate(request.url)
      })
      .catch(() => {}),
  )
  return kept
}
