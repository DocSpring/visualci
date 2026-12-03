// A stand-in for GitHub in the journeys (scripts/journeys/run.sh): the app's GITHUB_URL points here, so the
// framework's social login and the app's own GitHub calls (at <GITHUB_URL>/api/v3, as for a GitHub Enterprise
// Server) reach it instead of github.com. Production refuses any GITHUB_URL but github.com (forge::check_github).
//
// It plays one person, journey-ada, who approves every sign-in at once: /login/oauth/authorize sends the browser
// straight back to the app's callback with a code, as GitHub does for an app the person already authorized.
//
//   node github-stub.mjs [port]     (default 5198)
//
// GET /_stub/requests lists the requests it has answered, for a journey to check what the app asked; POST /_stub/person
// with a JSON body ({ id, login, name, email }) makes it someone else from the next sign-in on (someone new).
import { createServer } from 'node:http'

const port = Number(process.argv[2] ?? 5198)
let person = {
  id: 424242,
  login: 'journey-ada',
  name: 'Ada Journey',
  email: 'ada@journeys.test',
  avatar_url: null,
}
const requests = []

function json(res, status, body) {
  res.writeHead(status, { 'content-type': 'application/json' })
  res.end(JSON.stringify(body))
}

createServer(async (req, res) => {
  const url = new URL(req.url, `http://${req.headers.host}`)
  const path = url.pathname.replace(/^\/api\/v3/, '')
  if (url.pathname !== '/_stub/requests') requests.push(`${req.method} ${url.pathname}`)
  // Read the body (the token exchange's form, or a new person)
  let body = ''
  for await (const chunk of req) body += chunk

  if (url.pathname === '/_stub/person' && req.method === 'POST') {
    person = { avatar_url: null, ...JSON.parse(body) }
    return json(res, 200, person)
  }

  if (url.pathname === '/_stub/requests') return json(res, 200, requests)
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
  if (path === '/user') return json(res, 200, person)
  if (path === '/user/emails') return json(res, 200, [{ email: person.email, primary: true, verified: true }])
  if (path === '/user/installations') return json(res, 200, { total_count: 0, installations: [] })
  json(res, 404, { message: 'Not Found (journeys GitHub stub)', path: url.pathname })
}).listen(port, '127.0.0.1', () => console.log(`GitHub stub on http://127.0.0.1:${port}`))
