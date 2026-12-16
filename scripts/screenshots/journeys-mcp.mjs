// MCP for the journeys (journeys.mjs): an MCP client connecting through OAuth as Claude Code or Cursor does, and calls
// to /mcp with any bearer token (an OAuth access token, or a project token as CI holds).
import { createHash, randomBytes } from 'node:crypto'
import { createServer } from 'node:http'

const MCP = 'https://mcp.visualci.test'
/** The CI API's host, where the CLI creates builds. */
export const API = 'https://api.visualci.test'
export const APP = 'https://app.visualci.test'

export function expect(condition, message) {
  if (!condition) throw new Error(message)
}

/** The body of an answer that must be OK, as JSON. */
export async function json(response, what) {
  const text = await response.text()
  expect(response.ok(), `${what} answered ${response.status()}: ${text.slice(0, 300)}`)
  return JSON.parse(text)
}

/** A JSON-RPC call to /mcp (or `at`) with a bearer token; the raw answer. */
export function rpc(api, token, method, params = {}, at = '/mcp') {
  return api.post(`${MCP}${at}`, {
    data: { jsonrpc: '2.0', id: 1, method, params },
    headers: { authorization: `Bearer ${token}`, accept: 'application/json, text/event-stream' },
    failOnStatusCode: false,
  })
}

/** A JSON-RPC call's result, failing on an error. */
export async function result(response, what) {
  const body = await json(response, what)
  expect(!body.error, `${what}: ${JSON.stringify(body.error)}`)
  return body.result
}

/** Calls a tool and returns its structured answer, failing when the tool answers with an error. */
export async function tool(api, token, name, args = {}) {
  const r = await result(await rpc(api, token, 'tools/call', { name, arguments: args }), name)
  const text = (r.content ?? []).map((c) => c.text ?? '').join(' ')
  expect(!r.isError, `${name} refused: ${text.slice(0, 400)}`)
  return r.structuredContent ?? JSON.parse(text)
}

/** Polls `get_build` until the build has finished comparing (completed or failed), up to a minute. */
export async function finished(api, token, build, project) {
  const args = project ? { project, build } : { build }
  for (let i = 0; i < 120; i++) {
    const b = await tool(api, token, 'get_build', args)
    if (!['receiving', 'processing', 'queued'].includes(b.state)) return b
    await new Promise((r) => setTimeout(r, 500))
  }
  throw new Error(`build ${build} was still comparing after a minute`)
}

/**
 * Connects an MCP client through OAuth: discovery on the MCP host, dynamic registration with a loopback redirect,
 * the consent page on the app host (signing in through "GitHub" first, on `page`), and the code for tokens.
 * `onSignIn` and `onConsent` run on those pages (screenshots, checks). Returns the tokens and the server's metadata.
 */
export async function connectWithOAuth({ api, page, clientName, onSignIn, onConsent }) {
  // Discover: /mcp names its authorization server, which names its endpoints
  const challenge = await api.post(`${MCP}/mcp`, { data: {}, headers: { accept: 'application/json, text/event-stream' } })
  expect(challenge.status() === 401, `signed out, /mcp answered ${challenge.status()}`)
  const resource = await json(await api.get(`${MCP}/.well-known/oauth-protected-resource/mcp`), 'the resource metadata')
  expect(resource.resource === `${MCP}/mcp`, `the resource metadata names ${resource.resource}`)
  expect(resource.authorization_servers?.includes(MCP), `its authorization servers: ${resource.authorization_servers}`)
  const server = await json(await api.get(`${MCP}/.well-known/oauth-authorization-server`), 'the server metadata')
  expect(server.authorization_endpoint === `${APP}/oauth/authorize`, `consent at ${server.authorization_endpoint}`)
  expect(server.token_endpoint === `${MCP}/oauth/token`, `tokens at ${server.token_endpoint}`)
  expect(server.code_challenge_methods_supported?.includes('S256'), 'the server offers no S256 PKCE')

  // The client's loopback listener, as a desktop client runs one: it takes the code from the redirect. On a port the
  // OS picks, never a fixed one (6 Dec 2026, run 47649977268: "listen EADDRINUSE: address already in use
  // 127.0.0.1:33418").
  const listener = createServer((req, res) => {
    res.writeHead(200, { 'content-type': 'text/html' })
    res.end('<p>Connected. You can close this tab.</p>')
  })
  try {
    await new Promise((resolve, reject) => listener.once('error', reject).listen(0, '127.0.0.1', resolve))
    const redirect = `http://127.0.0.1:${listener.address().port}/callback`
    const client = await json(
      await api.post(server.registration_endpoint, {
        data: { client_name: clientName, redirect_uris: [redirect], token_endpoint_auth_method: 'none' },
      }),
      'registration',
    )
    expect(client.client_id, 'registration returned no client_id')

    // Authorize: PKCE (S256), signed out, so through GitHub first, then the consent page
    const verifier = randomBytes(32).toString('base64url')
    const state = randomBytes(8).toString('hex')
    const authorize = new URL(server.authorization_endpoint)
    for (const [k, v] of Object.entries({
      response_type: 'code',
      client_id: client.client_id,
      redirect_uri: redirect,
      code_challenge: createHash('sha256').update(verifier).digest('base64url'),
      code_challenge_method: 'S256',
      scope: 'mcp',
      resource: `${MCP}/mcp`,
      state,
    }))
      authorize.searchParams.set(k, v)
    await page.goto(authorize.toString())
    const signInPath = new URL(page.url()).pathname
    expect(signInPath === '/login', `signed out, the consent page went to ${page.url()}, not the sign-in page`)
    await onSignIn?.()
    await page.getByRole('link', { name: 'Sign in with GitHub' }).click()
    await page.waitForURL((url) => url.host === 'app.visualci.test' && url.pathname === '/oauth/authorize', { timeout: 15000 })
    await page.getByRole('button', { name: 'Allow' }).waitFor()
    await onConsent?.()
    await page.getByRole('button', { name: 'Allow' }).click()
    await page.waitForURL((url) => url.href.startsWith(redirect), { timeout: 15000 })
    const back = new URL(page.url())
    expect(back.searchParams.get('state') === state, `the redirect's state is ${back.searchParams.get('state')}`)
    const code = back.searchParams.get('code')
    expect(code, `no code in the redirect: ${page.url()}`)

    // Token: the code and the verifier for an access token (vca_) and a refresh token (vcr_)
    const tokens = await json(
      await api.post(server.token_endpoint, {
        form: { grant_type: 'authorization_code', code, code_verifier: verifier, client_id: client.client_id, redirect_uri: redirect, resource: `${MCP}/mcp` },
      }),
      'the token exchange',
    )
    expect(tokens.access_token?.startsWith('vca_'), `the access token isn't a vca_ token: ${tokens.access_token?.slice(0, 4)}`)
    expect(tokens.refresh_token?.startsWith('vcr_'), `the refresh token isn't a vcr_ token: ${tokens.refresh_token?.slice(0, 4)}`)
    const init = { protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: 'journeys', version: '1' } }
    const initialized = await result(await rpc(api, tokens.access_token, 'initialize', init), 'initialize')
    expect(initialized.serverInfo, `initialize returned no serverInfo: ${JSON.stringify(initialized)}`)
    return { tokens, server, client }
  } finally {
    listener.close()
  }
}

/** A step's shot at 1440 and at 390 wide (`<step>-1440`, `<step>-390`), light and dark, then the journey's own
 *  width and the light theme again. */
export async function bothWidths(page, shot, step) {
  const was = page.viewportSize()
  for (const scheme of ['light', 'dark']) {
    await page.emulateMedia({ colorScheme: scheme })
    for (const width of [1440, 390]) {
      await page.setViewportSize({ width, height: 800 })
      await shot(`${step}-${width}${scheme === 'dark' ? '-dark' : ''}`)
    }
  }
  await page.emulateMedia({ colorScheme: 'light' })
  await page.setViewportSize(was)
}

/**
 * The consent page for an app VisualCI knows: Claude Code, by its client metadata URL, stored by run.sh so nothing is
 * fetched from claude.ai. Its name first, and where its details come from behind the (?), shown open. Only the page:
 * nothing is approved.
 */
export async function shootKnownConsent({ page, shot, server }) {
  const known = new URL(server.authorization_endpoint)
  for (const [k, v] of Object.entries({
    response_type: 'code',
    client_id: 'https://claude.ai/oauth/claude-code-client-metadata',
    redirect_uri: 'http://localhost:33418/callback',
    code_challenge: 'E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM',
    code_challenge_method: 'S256',
    scope: 'mcp',
    resource: `${MCP}/mcp`,
    state: 'journeys-known-app',
  }))
    known.searchParams.set(k, v)
  await page.goto(known.toString())
  await page.getByRole('button', { name: 'Allow' }).waitFor()
  const text = await page.locator('body').innerText()
  expect(text.includes('Claude Code wants to use your VisualCI account'), `a known app's consent: ${text.slice(0, 300)}`)
  expect(!text.includes('details come from'), `a known app's details aren't behind the (?): ${text.slice(0, 300)}`)
  await bothWidths(page, shot, 'consent-known')
  await page.locator('summary[aria-label="About this app"]').click()
  await shot('consent-known-about')
}
