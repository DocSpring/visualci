// The app's shell, from the browser (sc-11292). Every app page is the same index.html, and from far away fetching it
// costs a whole round trip before anything starts (about 330 ms from New Zealand). This worker answers a navigation to
// an app page with the copy it kept, at once, and fetches the page again meanwhile to keep that copy current. The
// page's early reads (index.html) then start straight away.
//
// It only answers paths whose first segment it has seen the server answer with the shell (`x-visualci-shell`), so a
// server page (sign-in, OAuth, /device) is never mistaken for one. When the server answers a path differently from
// what was kept (an organization's old slug now redirects), the worker forgets that segment and loads the page again
// from the server. API reads, assets and streams never come here: it handles navigations only.
//
// Kill switch: set ENABLED to false and deploy. Each browser then drops its copy and unregisters the worker at its
// next visit (the server sends sw.js with no-cache, so browsers check it on every navigation).

const ENABLED = true
const CACHE = 'vci-shell-v1'
const SHELL = '/__vci/shell'
const SEGMENTS = '/__vci/segments'

self.addEventListener('install', () => self.skipWaiting())

self.addEventListener('activate', (event) => {
  event.waitUntil(ENABLED ? self.clients.claim() : off())
})

async function off() {
  await caches.delete(CACHE)
  await self.registration.unregister()
}

self.addEventListener('fetch', (event) => {
  const request = event.request
  if (!ENABLED || request.mode !== 'navigate' || request.method !== 'GET') return
  event.respondWith(navigate(event))
})

const firstSegment = (url) => new URL(url).pathname.split('/').filter(Boolean)[0] || ''

async function segments(cache) {
  const kept = await cache.match(SEGMENTS)
  return kept ? kept.json() : {}
}

/** Keep what the server answered for this segment: the shell (and its copy), or that the segment isn't the app's. */
async function learn(segment, response) {
  const shell = response.ok && response.type === 'basic' && response.headers.get('x-visualci-shell') === '1'
  const cache = await caches.open(CACHE)
  if (shell) await cache.put(SHELL, response.clone())
  if (segment) {
    const known = await segments(cache)
    // A segment the server ever answered with something else is never answered from here again
    const next = shell && known[segment] !== false
    if (known[segment] !== next) {
      known[segment] = next
      await cache.put(SEGMENTS, new Response(JSON.stringify(known), { headers: { 'content-type': 'application/json' } }))
    }
  }
  return shell
}

async function navigate(event) {
  const request = event.request
  const segment = firstSegment(request.url)
  const network = fetch(request)
  // Cloned before the page reads the body
  const update = network.then((response) => learn(segment, response.clone()))
  const cache = await caches.open(CACHE)
  const kept = segment && (await segments(cache))[segment] === true ? await cache.match(SHELL) : undefined
  if (!kept) {
    event.waitUntil(update.catch(() => {}))
    return network
  }
  event.waitUntil(
    update
      .then(async (shell) => {
        if (shell) return
        // The server answers this path with something else now: load it from there. The page may not be open yet.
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
