// The account page's cigen passes (/account/cigen, sc-9205). The empty state is the server's own answer: nobody in
// the seed holds a pass. The rest answer the page's reads in the browser. The store's expiry runs on the server's clock,
// and passes seeded for the shots' fixed clock (20 November 2026) would have expired by then.

const OWNER = '5007'
const ENGINE = 700101
const WEB = 700102
const KEY = (job, hash) => `cigen/1/0/${job}/${hash.repeat(64 / hash.length)}`

const skylark = (manage) => ({
  id: OWNER,
  login: 'skylark',
  kind: 'Organization',
  manage,
  passes: 1284,
  cap: 50000,
  recorded_today: 96,
  repositories: [
    { id: ENGINE, name: 'skylark/engine', passes: 1032, trusted: 611, newest: '2026-11-20T14:41:00Z', trusted_refs: ['release/*'] },
    { id: WEB, name: 'skylark/web', passes: 252, trusted: 0, newest: '2026-11-20T11:08:00Z', trusted_refs: [] },
  ],
})

const pass = (job, hash, trusted, ref, sha, at) => ({
  key: KEY(job, hash),
  job,
  trusted,
  sha: sha.repeat(40 / sha.length),
  ref,
  run_url: `https://github.com/skylark/engine/actions/runs/1${sha.repeat(9 / sha.length)}`,
  recorded_at: at,
  last_hit_at: at,
})

const PASSES = [
  pass('test', 'a3', true, 'refs/heads/main', '7c1e9', '2026-11-20T14:41:00Z'),
  pass('test', 'b8', false, 'refs/pull/312/merge', '4f0d2', '2026-11-20T13:55:00Z'),
  pass('test', 'c5', true, 'refs/heads/release/2.4', 'e2a81', '2026-11-19T17:20:00Z'),
  pass('test', 'd1', true, 'refs/heads/main', '90b3c', '2026-11-18T09:12:00Z'),
]

const PURGED = KEY('test', 'f4')
const WHY = {
  key: PURGED,
  passes: [],
  events: [
    { kind: 'purged', trusted: true, sha: '3b6a0'.repeat(8), ref: 'refs/heads/main', by: 'Mary Jackson', at: '2026-11-20T10:02:00Z' },
    { kind: 'recorded', trusted: true, sha: '3b6a0'.repeat(8), ref: 'refs/heads/main', by: null, at: '2026-11-17T16:30:00Z' },
  ],
  newest_of_job: PASSES[0],
}

/** Ada's own account, beside an organization she only views. */
const ADA = {
  id: '1001',
  login: 'ada',
  kind: 'User',
  manage: true,
  passes: 38,
  cap: 50000,
  recorded_today: 0,
  repositories: [{ id: 700201, name: 'ada/notebook', passes: 38, trusted: 38, newest: '2026-11-16T08:47:00Z', trusted_refs: [] }],
}

/** The shots, each taken at `variants`. */
export function cigenShots(variants) {
  const reads = (manage) => ({
    '/api/ui/me/cigen': [200, { owners: manage ? [skylark(true)] : [ADA, skylark(false)] }],
    [`/api/ui/me/cigen/${OWNER}/repositories/${ENGINE}/passes`]: [200, { passes: PASSES }],
    [`/api/ui/me/cigen/${OWNER}/repositories/${WEB}/passes`]: [200, { passes: PASSES.slice(1, 3) }],
    [`/api/ui/me/cigen/${OWNER}/repositories/${ENGINE}/why`]: [200, WHY],
  })
  const opened = `/account/cigen?repository=${ENGINE}&job=test`
  return [
    ['app/account/cigen/empty', '/account/cigen', true, variants],
    ['app/account/cigen/owner', '/account/cigen', true, variants, { answer: reads(true) }],
    ['app/account/cigen/repository', opened, true, variants, { answer: reads(true) }],
    // The confirmations: a purge of one repository, and the trusted refs open to edit. Nothing is sent (capture.mjs `clicks`)
    ['app/account/cigen/purge', opened, true, variants, { answer: reads(true), clicks: ['Purge this repository'] }],
    ['app/account/cigen/trusted-refs', opened, true, variants, { answer: reads(true), clicks: ['Edit trusted refs'] }],
    // Why a job ran: its pass was purged, and the job's newest trusted pass has another key. No job filter: the
    // repository's newest passes
    ['app/account/cigen/why', `/account/cigen?repository=${ENGINE}&why=${encodeURIComponent(PURGED)}`, true, variants, { answer: reads(true) }],
    // A member of an organization, under their own account's passes: the organization's, without purges or edits.
    // skylark/web has no trusted pass yet and lists no trusted refs
    ['app/account/cigen/view-only', `/account/cigen?repository=${WEB}`, true, variants, { answer: reads(false) }],
  ]
}
