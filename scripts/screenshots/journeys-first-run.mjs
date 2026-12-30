// The first run (sc-11134): a brand-new person reaching a reviewed build, by both doors VisualCI has. Each journey
// fails where a step dead-ends, and counts the person's steps and the agent's tool calls against a budget, written to
// <out>/first-run-counts.json (the numbers on the board).
//   - first-run-from-the-site-to-a-reviewed-build: the site, sign in, install the App, pick a repository, the GitHub
//     Actions workflow (no token: it signs in with GitHub's ID token), two CI builds (the default branch's, then a pull
//     request's change), then the review in the browser.
//   - first-run-through-a-coding-agent: an agent connects over MCP, sends the person to install the App, then sets up
//     CI and reviews the change itself, over MCP.
import { createHash } from 'node:crypto'
import { writeFile } from 'node:fs/promises'
import { deflateSync, crc32 } from 'node:zlib'
import { request } from 'playwright'
import { API, APP, connectWithOAuth, expect, finished, json, tool } from './journeys-mcp.mjs'

// The budgets: today's counts. Lower these as the first run gets shorter, never raise them without saying why in the
// PR. A person's step is one thing they do (a click, a pick, a paste, opening a link, a step on GitHub or in their
// repository); the agent's calls are its MCP tool calls. CI's builds aren't the agent's: the workflow it adds sends
// them.
const BUDGET = {
  'first-run-from-the-site-to-a-reviewed-build': { person: 12, agent: 0 },
  'first-run-through-a-coding-agent': { person: 9, agent: 5 },
}

/** A 48×48 PNG, white with a square of `color` ([r, g, b]) at `at` ([x, y]). */
function png(color, at) {
  const size = 48
  const rows = []
  for (let y = 0; y < size; y++) {
    const row = Buffer.alloc(1 + size * 3, 255)
    row[0] = 0
    for (let x = 0; x < size; x++) {
      if (x >= at[0] && x < at[0] + 16 && y >= at[1] && y < at[1] + 16) row.set(color, 1 + x * 3)
    }
    rows.push(row)
  }
  const chunk = (type, data) => {
    const len = Buffer.alloc(4)
    len.writeUInt32BE(data.length)
    const body = Buffer.concat([Buffer.from(type), data])
    const crc = Buffer.alloc(4)
    crc.writeUInt32BE(crc32(body))
    return Buffer.concat([len, body, crc])
  }
  const header = Buffer.alloc(13)
  header.writeUInt32BE(size, 0)
  header.writeUInt32BE(size, 4)
  header.set([8, 2, 0, 0, 0], 8) // 8-bit RGB
  return Buffer.concat([
    Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]),
    chunk('IHDR', header),
    chunk('IDAT', deflateSync(Buffer.concat(rows))),
    chunk('IEND', Buffer.alloc(0)),
  ]).toString('base64')
}
const BEFORE = png([37, 99, 235], [8, 8])
const AFTER = png([37, 99, 235], [24, 16])

// A commit's SHA from its label: the same every run, so the build page's short SHA doesn't change the screenshot
const sha = (label) => createHash('sha1').update(label).digest('hex')

/** One path's counts: the person's steps and the agent's calls, each with what it was. */
function counter(name) {
  const c = { name, person: [], agent: [], waits: 0 }
  c.step = (what) => c.person.push(what)
  c.call = (what) => c.agent.push(what)
  c.check = () => {
    const budget = BUDGET[name]
    console.log(`     ${name}: ${c.person.length} steps for the person, ${c.agent.length} agent calls, ${c.waits} waits`)
    expect(c.person.length <= budget.person, `${name} took ${c.person.length} steps, over its budget of ${budget.person}: ${c.person.join('; ')}`)
    expect(c.agent.length <= budget.agent, `${name} took ${c.agent.length} agent calls, over its budget of ${budget.agent}: ${c.agent.join('; ')}`)
    // A repository is picked once: the stranger run picked it on GitHub and again in VisualCI (sc-11121)
    const picks = c.person.filter((s) => s.startsWith('pick '))
    expect(picks.length <= 1, `${name} picked a repository ${picks.length} times: ${picks.join('; ')}`)
  }
  return c
}

/**
 * CI's two builds with a project token, as the CLI sends them: the default branch's first (approved as it is: nothing
 * to compare with) and a pull request's, with one screenshot changed. Returns the pull request's build, compared.
 * `count` counts the calls as an agent's when an agent sends them.
 */
async function twoBuilds({ api, token, project, defaultBranch, count }) {
  const call = async (name, args) => {
    count?.call(name)
    return tool(api, token, name, project ? { project, ...args } : args)
  }
  const send = async (args, content) => {
    // Created through the CI API as the CLI does in GitHub Actions, naming its CI: MCP's create_build is an agent's
    // build sent by hand, which leaves "Add VisualCI to CI" undone
    const made = await api.post(`${API}/api/v1/builds`, {
      data: { mode: 'ci', environment: 'ci', environment_info: { provider: 'github' }, ...args },
      headers: { authorization: `Bearer ${token}` },
      failOnStatusCode: false,
    })
    const build = await json(made, 'POST /api/v1/builds')
    count?.call('create_build')
    await call('upload_snapshots', {
      build: build.number,
      files: [{ name: 'home', platform: 'chrome-linux', filename: 'home.png', content_base64: content }],
    })
    await call('finalize_build', { build: build.number })
    if (count) count.waits++
    return finished(api, token, build.number, project)
  }
  const main = sha('main')
  const base = await send({ commit: main, branch: defaultBranch }, BEFORE)
  expect(base.state === 'completed', `the default branch's first build ended ${base.state}: ${base.error ?? ''}`)
  expect(base.review_state !== 'pending', `the default branch's first build waits for review (${base.review_state}): nothing to compare it with`)
  const change = await send(
    { commit: sha('first-change'), branch: 'first-change', pr_number: 1, base_branch: defaultBranch, parent_commits: [main] },
    AFTER,
  )
  expect(change.state === 'completed', `the pull request's build ended ${change.state}: ${change.error ?? ''}`)
  expect(change.review_state === 'pending', `the pull request's changed screenshot isn't waiting for review: ${change.review_state}`)
  return change
}

/** Waits until GitHub's install has sent the browser back to the app's repository picker. */
const onPicker = (page) =>
  page.waitForURL((url) => url.host === 'app.visualci.test' && /^\/[^/]+\/repositories$/.test(url.pathname), { timeout: 20000 })

/** Waits for the importer's progress bar to fill: every picked repository is a project. */
/** A build page's header with its links to the forge (the pull request "on GitHub", the commit): they come from the
 *  project's read, which can answer after the build's, and a shot taken between them has plain text there (build
 *  3895). Every build page this journey shows links to a repository. */
const forgeLinksDrawn = (page) => page.locator('.build-meta a[target="_blank"]').first().waitFor({ timeout: 15000 })

export function importerFinished(page) {
  return page.waitForFunction(() => {
    const bar = document.querySelector('.picker-progress progress')
    return bar instanceof HTMLProgressElement && bar.value === bar.max
  })
}

/** On the repository picker the App's install landed on: picks the first repository and adds it. Returns its project. */
async function pickOne(page, login, shot, count) {
  await page.getByText('1–2 of 2').waitFor()
  await shot('picker')
  await page.getByRole('checkbox', { name: `${login}/repo-001` }).check()
  count.step('pick a repository')
  await page.getByRole('button', { name: /^Add 1 repositor/ }).click()
  count.step('click "Add 1 repository"')
  await page.getByRole('heading', { name: /^Added 1 project/ }).waitFor({ timeout: 30000 })
  // What's next follows what's done: both ways in (a coding agent, or CI by hand) before either, else the next step
  await page.getByRole('button', { name: /^(Next: |Connect your coding agent$)/ }).waitFor()
  await importerFinished(page)
  await shot('added')
}

/** A project token made through the app's own API as the signed-in person, standing in for CI's ID token. */
async function standInToken(page, org, project) {
  const made = await page.evaluate(
    async ([o, p]) => {
      const xsrf = document.cookie.split('; ').find((c) => c.startsWith('XSRF-TOKEN='))?.slice('XSRF-TOKEN='.length)
      const headers = { accept: 'application/json', 'content-type': 'application/json' }
      if (xsrf) headers['x-xsrf-token'] = decodeURIComponent(xsrf)
      const res = await fetch(`/api/ui/orgs/${o}/projects/${p}/tokens`, { method: 'POST', headers, body: JSON.stringify({ name: 'CI' }) })
      return { status: res.status, body: await res.json().catch(() => null) }
    },
    [org, project],
  )
  expect(made.body?.token?.startsWith('vci_'), `no project token to stand in for CI: ${JSON.stringify(made).slice(0, 200)}`)
  return made.body.token
}

export async function firstRunJourneys({ journey, out, stub, signInAs }) {
  const counts = []

  await journey('first-run-from-the-site-to-a-reviewed-build', async ({ page, shot }) => {
    const count = counter('first-run-from-the-site-to-a-reviewed-build')
    const who = { id: 610001, login: 'journey-first', name: 'Fern First', email: 'first@journeys.test' }
    await signInAs(page, shot, who)
    count.step('open visualci.com')
    count.step('click "Sign in with GitHub"')
    await stub(page, '/_stub/target', { account: { id: who.id, login: who.login, type: 'User' }, selection: 'all', count: 2 })
    await page.getByRole('link', { name: 'Install on GitHub' }).first().waitFor({ timeout: 15000 })
    await shot('signed-in')
    await page.getByRole('link', { name: 'Install on GitHub' }).first().click()
    count.step('click "Install on GitHub"')
    count.step('on GitHub, install the App on their account')
    await onPicker(page)
    const org = new URL(page.url()).pathname.split('/')[1]
    await pickOne(page, who.login, shot, count)

    await page.getByRole('button', { name: 'Add VisualCI to CI yourself' }).click()
    count.step('click "Add VisualCI to CI yourself"')
    await page.waitForURL((url) => url.pathname === `/${org}`)
    // The CI door never goes through the coding agent's step: CI's own step is open, on the hand setup
    const agentStep = page.locator('.setup-step-head', { hasText: 'Connect your coding agent' })
    expect((await agentStep.getAttribute('aria-expanded')) !== 'true', 'the CI door opened the coding agent step')
    // GitHub Actions needs no token: the workflow's id-token: write signs each run in (sc-12401)
    await page.locator('.ci-snippet figure.code', { hasText: 'id-token: write' }).waitFor()
    expect(
      (await page.getByRole('button', { name: 'Create a token' }).count()) === 0,
      'the CI step asks for a token on GitHub Actions, which signs in with the run\'s ID token',
    )
    await shot('ci-snippet')
    count.step('add the workflow from the snippet to the default branch and push')
    count.step('open a pull request that changes a screenshot')

    // The project's own page before CI's first build (not a step on the path)
    await page.goto(`${APP}/${org}/repo-001`)
    await page.getByRole('heading', { name: 'No builds yet' }).waitFor()
    await shot('waiting-for-first-run')

    // CI: the default branch's build, then the pull request's. The real workflow signs in with GitHub's ID token, which
    // the journeys can't mint, so a project token made here (not a step of the person's) stands in for it
    const token = await standInToken(page, org, 'repo-001')
    const api = await request.newContext({ ignoreHTTPSErrors: true })
    try {
      const settings = await tool(api, token, 'get_project')
      const defaultBranch = settings.settings?.default_branch
      expect(defaultBranch, `get_project names no default branch: ${JSON.stringify(settings).slice(0, 300)}`)
      const change = await twoBuilds({ api, token, defaultBranch })

      // Back in VisualCI: the next step leads to the build waiting for review, and approving it finishes setup
      await page.goto(`${APP}/${org}`)
      count.step('come back to VisualCI')
      const open = page.getByRole('link', { name: `Open build #${change.number}` })
      await open.waitFor({ timeout: 15000 })
      await shot('review-step')
      await open.click()
      count.step(`click "Open build #${change.number}"`)
      await page.getByRole('button', { name: 'Approve all' }).waitFor()
      await forgeLinksDrawn(page)
      await shot('build-waiting')
      await page.getByRole('button', { name: 'Approve all' }).click()
      count.step('click "Approve all"')
      await page.getByRole('button', { name: 'Approve all' }).waitFor({ state: 'detached', timeout: 15000 })
      await forgeLinksDrawn(page)
      await shot('build-approved')
      const after = await tool(api, token, 'get_build', { build: change.number })
      expect(after.review_state === 'approved' && after.result === 'approved', `after "Approve all", the build is ${after.result}`)
      const orgNow = await page.evaluate((o) => fetch(`/api/ui/orgs/${o}`, { headers: { accept: 'application/json' } }).then((r) => r.json()), org)
      expect(orgNow.setup?.complete, `setup isn't complete after a reviewed build: ${JSON.stringify(orgNow.setup?.steps)}`)
    } finally {
      await api.dispose()
    }
    counts.push(count)
    count.check()
  })

  await journey('first-run-through-a-coding-agent', async ({ page, shot }) => {
    const count = counter('first-run-through-a-coding-agent')
    const who = { id: 610002, login: 'journey-agent', name: 'Ada Agent', email: 'agent@journeys.test' }
    await stub(page, '/_stub/person', who)
    const api = await request.newContext({ ignoreHTTPSErrors: true })
    try {
      count.step('add VisualCI to the coding agent (one command)')
      count.step('start a new agent session, so its VisualCI tools load')
      count.step('ask the agent to set up VisualCI')
      const { tokens } = await connectWithOAuth({ api, page, clientName: 'Journeys Coding Agent', onConsent: () => shot('consent') })
      count.step('click "Sign in with GitHub"')
      count.step('click "Allow"')
      const agent = tokens.access_token
      const call = async (name, args = {}) => {
        count.call(name)
        return tool(api, agent, name, args)
      }

      // whoami says what's next: the GitHub App, at a full address the agent hands the person
      const me = await call('whoami')
      expect(me.email === who.email, `whoami is ${me.email}`)
      const own = me.organizations?.[0]
      expect(own, `a new person has no organization: ${JSON.stringify(me).slice(0, 300)}`)
      expect(own.setup?.next === 'install_github_app', `whoami's next step is ${own.setup?.next}, not install_github_app`)
      const installUrl = own.setup?.install_url
      expect((installUrl ?? '').startsWith('https://'), `whoami's install_url isn't a full address: ${installUrl}`)

      // Without GitHub, the agent can still make a project for a comparison of its own (what user 4 was offered)
      const scratch = await tool(api, agent, 'create_project', { org: own.slug, slug: 'try-it', name: 'Try it' })
      expect(scratch.project === `${own.slug}/try-it`, `create_project made ${scratch.project}`)

      await stub(page, '/_stub/target', { account: { id: who.id, login: who.login, type: 'User' }, selection: 'all', count: 2 })
      await page.goto(installUrl)
      count.step('open the install link the agent gave')
      count.step('on GitHub, install the App on their account')
      await onPicker(page)
      await pickOne(page, who.login, shot, count)

      // The agent adds the GitHub Actions workflow (id-token: write, no secret) and reviews the pull request's change
      // itself
      const after = await call('whoami')
      const project = after.organizations?.find((o) => o.slug === own.slug)?.projects?.find((p) => p.endsWith('/repo-001'))
      expect(project, `after picking, whoami lists no project for repo-001: ${JSON.stringify(after.organizations)}`)
      // CI's builds sign in with GitHub's ID token, which the journeys can't mint: a project token made here, not one of
      // the agent's calls, stands in for it
      const created = await tool(api, agent, 'create_project_token', { project, name: 'CI' })
      const ciToken = created.token
      expect(ciToken?.startsWith('vci_'), `create_project_token gave no vci_ token: ${JSON.stringify(created).slice(0, 200)}`)
      const settings = await tool(api, ciToken, 'get_project')
      const change = await twoBuilds({ api, token: ciToken, defaultBranch: settings.settings?.default_branch })
      await call('review', { project, build: change.number, action: 'approve', note: 'The square moved, as the pull request meant.' })
      const reviewed = await call('get_build', { project, build: change.number })
      expect(reviewed.review_state === 'approved' && reviewed.result === 'approved', `after review, the build is ${reviewed.result}`)
      const done = await call('whoami')
      const setup = done.organizations?.find((o) => o.slug === own.slug)?.setup
      // Every step done: nothing next, and no claim beyond that (whoami doesn't say the setup is complete)
      expect(setup && setup.next === null && setup.steps.every((s) => s.done) && !('complete' in setup), `whoami's setup after the agent's review: ${JSON.stringify(setup)}`)
      await page.goto(`${APP}/${own.slug}/repo-001/builds/${change.number}`)
      await page.getByRole('heading', { name: new RegExp(`Build\\s*#${change.number}`) }).waitFor()
      await forgeLinksDrawn(page)
      await shot('build-approved')
    } finally {
      await api.dispose()
    }
    counts.push(count)
    count.check()
  })

  // One repository listed: it comes ticked, so the only step left is "Add 1 repository". User 25 (30 Dec 2026) reached
  // the picker with one repository and left without ticking it. It's ticked on the way back from the organization's
  // page too, whose link names no installation, and on an "All repositories" installation
  await journey('setup-with-one-repository-comes-ticked', async ({ page, shot }) => {
    const who = { id: 610003, login: 'journey-single', name: 'Sid Single', email: 'single@journeys.test' }
    await signInAs(page, shot, who)
    await stub(page, '/_stub/target', { account: { id: who.id, login: who.login, type: 'User' }, selection: 'all', count: 1 })
    await page.getByRole('link', { name: 'Install on GitHub' }).first().click()
    await onPicker(page)
    const org = new URL(page.url()).pathname.split('/')[1]
    await page.getByText('1–1 of 1').waitFor()
    expect(await page.getByRole('checkbox', { name: `${who.login}/repo-001` }).isChecked(), 'the one repository ticked')
    await page.getByRole('button', { name: /^Add 1 repositor/ }).waitFor()
    await shot('one-repository-picker')
    // The organization page's link to the picker names no installation
    await page.goto(`${APP}/${org}/repositories`)
    await page.getByText('1–1 of 1').waitFor()
    expect(await page.getByRole('checkbox', { name: `${who.login}/repo-001` }).isChecked(), 'ticked from the org page')
  })

  if (counts.length) {
    const summary = Object.fromEntries(
      counts.map((c) => [c.name, { person_steps: c.person.length, agent_calls: c.agent.length, waits: c.waits, steps: c.person, calls: c.agent }]),
    )
    await writeFile(`${out}/../first-run-counts.json`, `${JSON.stringify(summary, null, 2)}\n`)
  }
}
