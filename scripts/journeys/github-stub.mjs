// A stand-in for GitHub in the journeys (scripts/journeys/run.sh): the app's GITHUB_URL points here, so the
// framework's social login and the app's own GitHub calls (at <GITHUB_URL>/api/v3, as for a GitHub Enterprise
// Server) reach it instead of github.com. Production refuses any GITHUB_URL but github.com (forge::check_github).
//
// It plays one person at a time, journey-ada at first, who approves every sign-in at once: /login/oauth/authorize sends
// the browser straight back to the app's callback with a code, as GitHub does for an app the person already authorized.
//
// It also plays the GitHub App's side. "Install on GitHub" (/apps/visualci-com/installations/new) installs the App on
// the account POST /_stub/target named (by default the person's own account, with three repositories), sends the app
// the signed `installation` webhook, and redirects to the app's Setup URL with GitHub's state, as GitHub does. The
// installation's repositories answer the app's API calls (installation tokens, repositories, permissions: the person
// who installed it administers every repository).
//
//   node github-stub.mjs [port]     (default 5198)
//   STUB_APP_URL (where the app listens, for webhooks) and STUB_WEBHOOK_SECRET (the App's webhook secret)
//
// GET /_stub/requests lists the requests it has answered, for a journey to check what the app asked (POST
// /_stub/requests/clear empties it); POST /_stub/person with a JSON body ({ id, login, name, email }) makes it someone
// else from the next sign-in on; POST /_stub/target ({ account: { id, login, type }, selection, count | repos })
// says what the next install installs; POST /_stub/uninstall ({ id }) removes an installation, with its webhook;
// POST /_stub/webhook ({ kind, event }) sends the app any signed delivery.
import { createHmac } from 'node:crypto'
import { createServer } from 'node:http'

const port = Number(process.argv[2] ?? 5198)
const appUrl = process.env.STUB_APP_URL ?? 'http://127.0.0.1:5251'
const appPublic = process.env.STUB_APP_PUBLIC_URL ?? 'https://app.visualci.test'
const secret = process.env.STUB_WEBHOOK_SECRET ?? 'journeys-webhook'

let person = { id: 424242, login: 'journey-ada', name: 'Ada Journey', email: 'ada@journeys.test', avatar_url: null }
const people = new Map([[person.id, person]])
const requests = []
const timed = []
let listing = { slow_ms: 0, fail: false }
/** id -> { id, account, selection, repos: [{ id, full_name, private, archived }], members: [login], deleted } */
const installations = new Map()
let target = null
let nextInstallation = 5000
let nextRepository = 70000

function json(res, status, body) {
  res.writeHead(status, { 'content-type': 'application/json' })
  res.end(JSON.stringify(body))
}

/** `count` repositories `owner/repo-001`…, or the named ones. */
function repositories(owner, spec) {
  if (spec.repos) return spec.repos.map((r) => ({ id: r.id ?? nextRepository++, full_name: `${owner}/${r.name}`, private: r.private ?? true, archived: r.archived ?? false }))
  return Array.from({ length: spec.count ?? 3 }, (_, i) => ({
    id: nextRepository++,
    full_name: `${owner}/repo-${String(i + 1).padStart(3, '0')}`,
    private: true,
    archived: false,
  }))
}

/** A page of a list, as GitHub pages them (`per_page`, `page`). */
function page(list, url) {
  const per = Math.min(100, Number(url.searchParams.get('per_page') ?? 30))
  const n = Math.max(1, Number(url.searchParams.get('page') ?? 1))
  return list.slice((n - 1) * per, n * per)
}

const publicRepo = (r) => ({ id: r.id, full_name: r.full_name, name: r.full_name.split('/')[1], private: r.private, archived: r.archived })
const live = () => [...installations.values()].filter((i) => !i.deleted)
const byToken = (req) => installations.get(Number(String(req.headers.authorization ?? '').replace(/^(Bearer|token) inst-/, '')))
const repoNamed = (full) => {
  for (const i of live()) {
    const r = i.repos.find((x) => x.full_name.toLowerCase() === full.toLowerCase())
    if (r) return { installation: i, repo: r }
  }
  return null
}

/** Sends the app a signed webhook delivery, as GitHub does. */
async function deliver(kind, event) {
  const body = JSON.stringify(event)
  const signature = `sha256=${createHmac('sha256', secret).update(body).digest('hex')}`
  const r = await fetch(`${appUrl}/webhooks/github`, {
    method: 'POST',
    headers: { 'content-type': 'application/json', 'x-github-event': kind, 'x-github-delivery': `stub-${Date.now()}`, 'x-hub-signature-256': signature },
    body,
  })
  const text = await r.text()
  console.log(`webhook ${kind} ${event.action ?? ''} -> ${r.status} ${text}`)
  return { status: r.status, body: text }
}

createServer(async (req, res) => {
  const url = new URL(req.url, `http://${req.headers.host}`)
  const path = url.pathname.replace(/^\/api\/v3/, '')
  if (!url.pathname.startsWith('/_stub/')) {
    requests.push(`${req.method} ${url.pathname}`)
    // When each call came in and was answered, for the journeys that time a sign-in
    const call = { call: `${req.method} ${path}`, started: Date.now(), finished: null }
    timed.push(call)
    res.on('finish', () => (call.finished = Date.now()))
  }
  let body = ''
  for await (const chunk of req) body += chunk
  const input = () => (body ? JSON.parse(body) : {})
  let m

  // The journeys' controls
  if (url.pathname === '/_stub/person' && req.method === 'POST') {
    person = { avatar_url: null, ...input() }
    people.set(person.id, person)
    return json(res, 200, person)
  }
  if (url.pathname === '/_stub/requests') return json(res, 200, requests)
  if (url.pathname === '/_stub/requests/clear') {
    requests.length = 0
    timed.length = 0
    return json(res, 200, {})
  }
  if (url.pathname === '/_stub/timed') return json(res, 200, timed)
  // How listing the person's installations goes: `slow_ms` before answering, or `fail` with a 502
  if (url.pathname === '/_stub/listing' && req.method === 'POST') {
    listing = { slow_ms: 0, fail: false, ...input() }
    return json(res, 200, listing)
  }
  if (url.pathname === '/_stub/target' && req.method === 'POST') {
    target = input()
    return json(res, 200, target)
  }
  if (url.pathname === '/_stub/installations') return json(res, 200, [...installations.values()].map((i) => ({ ...i, repos: i.repos.length })))
  if (url.pathname === '/_stub/uninstall' && req.method === 'POST') {
    const i = installations.get(Number(input().id))
    if (!i) return json(res, 404, {})
    i.deleted = true
    const sender = people.get([...people.values()].find((p) => i.members.includes(p.login))?.id) ?? person
    const r = await deliver('installation', {
      action: 'deleted',
      installation: { id: i.id, account: i.account, repository_selection: i.selection },
      repositories: i.repos.map(publicRepo),
      sender: { id: sender.id, login: sender.login },
    })
    return json(res, 200, r)
  }
  if (url.pathname === '/_stub/webhook' && req.method === 'POST') {
    const { kind, event } = input()
    return json(res, 200, await deliver(kind, event))
  }

  // Signing in
  if (url.pathname === '/login/oauth/authorize') {
    const back = new URL(url.searchParams.get('redirect_uri'))
    back.searchParams.set('code', 'journey-code')
    back.searchParams.set('state', url.searchParams.get('state') ?? '')
    res.writeHead(302, { location: back.toString() })
    return res.end()
  }
  if (url.pathname === '/login/oauth/access_token') {
    return json(res, 200, { access_token: 'journey-token', token_type: 'bearer', scope: 'read:user,user:email' })
  }

  // Installing the App: on the target account (or the person's own), then back to the app's Setup URL
  if (url.pathname === '/apps/visualci-com/installations/new') {
    const spec = target ?? { account: { id: person.id, login: person.login, type: 'User' }, selection: 'all', count: 3 }
    target = null
    const id = nextInstallation++
    // `reuse`: installed again on the same account, with the same repositories (GitHub's IDs stay)
    const again = spec.reuse != null ? installations.get(Number(spec.reuse)) : null
    const installation = again
      ? { id, account: again.account, selection: again.selection, repos: again.repos, members: [person.login], deleted: false }
      : { id, account: spec.account, selection: spec.selection ?? 'all', repos: repositories(spec.account.login, spec), members: [person.login], deleted: false }
    installations.set(id, installation)
    await deliver('installation', {
      action: 'created',
      installation: { id, account: installation.account, repository_selection: installation.selection },
      repositories: installation.repos.map(publicRepo),
      sender: { id: person.id, login: person.login },
    })
    const back = new URL('/github/setup', appPublic)
    back.searchParams.set('installation_id', String(id))
    back.searchParams.set('setup_action', 'install')
    if (url.searchParams.get('state')) back.searchParams.set('state', url.searchParams.get('state'))
    res.writeHead(302, { location: back.toString() })
    return res.end()
  }

  // The person
  if (path === '/user') return json(res, 200, person)
  if (path === '/user/emails') return json(res, 200, [{ email: person.email, primary: true, verified: true }])
  if (path === '/user/installations') {
    if (listing.slow_ms) await new Promise((r) => setTimeout(r, listing.slow_ms))
    if (listing.fail) return json(res, 502, { message: 'Bad Gateway' })
    const mine = live().filter((i) => i.members.includes(person.login))
    return json(res, 200, { total_count: mine.length, installations: page(mine, url).map((i) => ({ id: i.id, account: i.account, repository_selection: i.selection })) })
  }
  if ((m = path.match(/^\/user\/installations\/(\d+)\/repositories$/))) {
    const i = installations.get(Number(m[1]))
    if (!i || i.deleted || !i.members.includes(person.login)) return json(res, 404, { message: 'Not Found' })
    const perms = { admin: true, maintain: true, push: true, triage: true, pull: true }
    return json(res, 200, { total_count: i.repos.length, repositories: page(i.repos, url).map((r) => ({ ...publicRepo(r), permissions: perms })) })
  }
  if ((m = path.match(/^\/user\/(\d+)$/))) {
    const p = people.get(Number(m[1]))
    return p ? json(res, 200, { id: p.id, login: p.login }) : json(res, 404, { message: 'Not Found' })
  }

  // The App
  if ((m = path.match(/^\/app\/installations\/(\d+)\/access_tokens$/))) {
    const i = installations.get(Number(m[1]))
    return i && !i.deleted ? json(res, 201, { token: `inst-${i.id}` }) : json(res, 404, { message: 'Not Found' })
  }
  if ((m = path.match(/^\/app\/installations\/(\d+)$/))) {
    const i = installations.get(Number(m[1]))
    return i && !i.deleted ? json(res, 200, { id: i.id, account: i.account, repository_selection: i.selection }) : json(res, 404, { message: 'Not Found' })
  }
  if (path === '/installation/repositories') {
    const i = byToken(req)
    if (!i) return json(res, 401, { message: 'Bad credentials' })
    return json(res, 200, { total_count: i.repos.length, repositories: page(i.repos, url).map(publicRepo) })
  }
  if ((m = path.match(/^\/orgs\/([^/]+)\/memberships\/([^/]+)$/))) {
    const i = live().find((x) => x.account.login.toLowerCase() === m[1].toLowerCase())
    if (!i || !i.members.includes(m[2])) return json(res, 404, { message: 'Not Found' })
    return json(res, 200, { state: 'active', role: 'admin' })
  }
  if ((m = path.match(/^\/orgs\/([^/]+)$/))) return json(res, 200, { login: m[1], name: m[1] })
  if ((m = path.match(/^\/users\/([^/]+)$/))) return json(res, 200, { login: m[1], name: m[1] })
  if ((m = path.match(/^\/repositories\/(\d+)$/))) {
    const r = live().flatMap((i) => i.repos).find((x) => x.id === Number(m[1]))
    return r ? json(res, 200, publicRepo(r)) : json(res, 404, { message: 'Not Found' })
  }
  if ((m = path.match(/^\/repos\/([^/]+\/[^/]+)\/installation$/))) {
    const found = repoNamed(m[1])
    return found ? json(res, 200, { id: found.installation.id }) : json(res, 404, { message: 'Not Found' })
  }
  if ((m = path.match(/^\/repos\/([^/]+\/[^/]+)\/collaborators\/([^/]+)\/permission$/))) {
    const found = repoNamed(m[1])
    if (!found || !found.installation.members.includes(m[2])) return json(res, 200, { permission: 'none', role_name: 'none' })
    return json(res, 200, { permission: 'admin', role_name: 'admin' })
  }
  if ((m = path.match(/^\/repos\/([^/]+\/[^/]+)\/collaborators\/([^/]+)$/))) {
    const found = repoNamed(m[1])
    res.writeHead(found && found.installation.members.includes(m[2]) ? 204 : 404)
    return res.end()
  }
  if ((m = path.match(/^\/repos\/([^/]+\/[^/]+)\/collaborators$/))) {
    const found = repoNamed(m[1])
    if (!found) return json(res, 404, { message: 'Not Found' })
    const members = [...people.values()].filter((p) => found.installation.members.includes(p.login))
    return json(res, 200, page(members.map((p) => ({ id: p.id, login: p.login, permissions: { admin: true, maintain: true, push: true, triage: true, pull: true }, role_name: 'admin' })), url))
  }
  if ((m = path.match(/^\/repos\/([^/]+\/[^/]+)$/))) {
    const found = repoNamed(m[1])
    return found ? json(res, 200, { ...publicRepo(found.repo), license: null }) : json(res, 404, { message: 'Not Found' })
  }
  json(res, 404, { message: 'Not Found (journeys GitHub stub)', path: url.pathname })
}).listen(port, '127.0.0.1', () => console.log(`GitHub stub on http://127.0.0.1:${port}`))
