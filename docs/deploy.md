# Deploying VisualCI

VisualCI runs on the products cluster (Hetzner k3s, managed in `talira-ai/infra`), in its own namespace `visualci`,
following the cluster's per-product rules (infra's AGENTS.md): default-deny NetworkPolicies, its own CloudNativePG
cluster with its own R2 backups, its own R2 bucket and token, secrets from 1Password through external-secrets.

CI (`.github/workflows/ci.yml`) builds `ghcr.io/docspring/visualci-app` (app/, `docker/app.Dockerfile`) and
`ghcr.io/docspring/visualci-renderer`
on every push to main and, when the repository variable `DEPLOY_ENABLED` is `true`, commits both digests to
`talira-ai/infra` `k3s/resources/visualci/kustomization.yaml` with the `INFRA_DEPLOY_KEY` secret (a write deploy key
on talira-ai/infra). The kustomization needs these lines for `scripts/ci/set_digests.py`:

```yaml
# visualci commit: 0000000000000000000000000000000000000000
images:
  - name: ghcr.io/docspring/visualci-app
    digest: sha256:0000000000000000000000000000000000000000000000000000000000000000
  - name: ghcr.io/docspring/visualci-renderer
    digest: sha256:0000000000000000000000000000000000000000000000000000000000000000
```

The ghcr packages are private: the namespace needs a pull secret (or make the packages public: the code will be open
source).

## Workloads

The app's manifests are in talira-ai/infra `k3s/resources/visualci/laravel`; the renderer's in `renderer.yaml` next to
it.

| Workload | Image and command | Node | Resources | Probes |
|---|---|---|---|---|
| web | app, `serve` (port 5150) | products-1 | 250m / 512Mi | readiness and liveness `GET /up` |
| worker (3) | app, `queue:work --queue=sign-in,default,low`: the sign-in listings first, then everything else but bundle unpacks, then the `low` queue (each Codeberg sign-in's hourly access recheck, spread over the hour); `terminationGracePeriodSeconds: 300`, so a build's run finishes after `SIGTERM` (`VISUALCI_FINISH_RUNS_WITHIN_SECONDS`, below) | products-1 | 250m / 512Mi | none over HTTP; `/status` covers it (below) |
| worker-sign-in | app, `queue:work --queue=sign-in`: only the listing after each GitHub sign-in (`SyncGithubAccess`), so a backlog of builds never holds one up | products-1 | 50m / 256Mi | `/status` `oldest_sign_in_sync_seconds`, alerted above 120 |
| worker-bundles | app, `queue:work --queue=bundles`: only bundle unpacks (`UnpackBundle`), a few minutes each, one at a time, so they never hold the build workers | products-1 | sized from the unpack peaks | `/status` `oldest_bundle_unpack_seconds`, alerted above 600 |
| scheduler | app, `schedule:work`: the scheduled jobs (below), each with its own heartbeat. Each minute's `schedule:run` raises `DB_MAX_CONNECTIONS` to 6 when lower: its dispatches run one after another, beside the builds sweep and one daily task, and it waits up to 30 s for a connection, not 5, as the workers do (`console::scheduler_pool`) | products-1 | 250m / 512Mi | the heartbeats |
| renderer | renderer (no args) | render-1 only: toleration `talira.ai/untrusted=true:NoSchedule`, `runtimeClassName: gvisor`, `automountServiceAccountToken: false` | 1 CPU / 1.5Gi each, 2 replicas on the cx23 (scale with the node) | liveness: `test $(( $(date +%s) - $(stat -c %Y /tmp/heartbeat) )) -lt 60` (touched after every poll, and every 10 s while a render is in hand); `terminationGracePeriodSeconds: 330`, which covers the 300 s render timeout and the renderer's 320 s of retries after SIGTERM |
| migrate | app, `migrate --force`, an ArgoCD Sync hook Job | products-1 | | |
| postgres | CloudNativePG, 1 instance, Postgres 17, 10Gi local-path, WAL + base backups to the `visualci-backups` R2 bucket | products-1 | 250m / 1Gi | |

web, worker and scheduler tolerate `talira.ai/products=true:NoSchedule` and select `talira.ai/role=products`.

## Environment

The ConfigMap `visualci-app-env` and the Secrets, the same for web, worker, scheduler and migrate. Every variable the
app reads is in `app/src/config.rs`, and the generated reference is
`frontend/content/docs/self-hosting/environment-variables.md`:

| Variable | Value |
|---|---|
| `DATABASE_URL` | the CNPG app login; `VISUALCI_DB_APPLICATION_NAME` and `DB_MAX_CONNECTIONS` per workload |
| `DB_CONNECTION`, `CACHE_STORE`, `SESSION_DRIVER`, `QUEUE_CONNECTION` | `pgsql`, then `database` for the rest: the cache, sessions and queue are in Postgres |
| `APP_KEY` | random, generated in the cluster |
| `APP_URL`, `VISUALCI_SITE_URL`, `VISUALCI_APP_URL`, `VISUALCI_API_URL`, `VISUALCI_MCP_URL` | `https://app.visualci.com`, then each host's address |
| `OAUTH_ISSUER`, `OAUTH_AUTHORIZATION_ENDPOINT` | `https://mcp.visualci.com` and `https://app.visualci.com/oauth/authorize` (production refuses to boot without them) |
| `VISUALCI_TRUSTED_PROXIES` | the pod ranges of the nodes running Envoy (production: `10.42.0.0/24,10.42.1.0/24`), never the untrusted render node's: a pod in a trusted range can set `X-Forwarded-For` to any address, a GitHub one included. Under flannel the ranges can't be narrowed to Envoy's pods, so the namespace's NetworkPolicies close that gap: default-deny, with `web-ingress` and `web-metrics-ingress` letting only Envoy (projectcontour, `app=envoy`), the renderers (`app=visualci-renderer`, untrusted) and Prometheus (monitoring) reach port 5150. Any other pod on the app nodes can't connect at all (checked 10 Dec 2026 with a busybox pod on talira-app-1), so the only trusted senders are Envoy and Prometheus. Changing either needs the other to hold. A proxy missing from it makes webhook deliveries arrive from a private address: never refused, but each logs an error naming the proxy (Sentry) and counts in `visualci_webhooks_untrusted_proxy_total` |
| `VISUALCI_RENDERER_TOKEN` | random, generated in the cluster (Secret `visualci-renderer-token`); the renderer reads the same variable |
| `VISUALCI_RENDERER_PORT` | 5151 (off unless set): the renderers' own port on each web pod (`http::renderer_port`). It serves only their claim, upload and complete routes and `/up`, drops every forwarded header and passes the request to port 5150 over loopback, which is never a trusted proxy, so nothing a renderer sends there is believed. Point the renderers' `VISUALCI_API_URL` at it (`http://web.visualci.svc:5151`, the `web` Service), and the network policy can then let only Envoy and Prometheus reach 5150 and only the renderers reach 5151; with the renderers off 5150, `VISUALCI_TRUSTED_PROXIES` can be the whole pod network (`10.42.0.0/16`) |
| `VISUALCI_MCP_CONCURRENCY` | optional, 8 by default: MCP tool calls one web process runs at once. A call that finds no free slot within 3 seconds is answered busy without starting, and a read-only call still running at its 25-second deadline is stopped, so this times the heaviest call bounds what MCP calls take of a web pod's memory (5 Dec 2026: retried calls OOM-killed both web pods; the build page isn't covered). The admin endpoint has 2 slots of its own, so staff tools still answer when these are full |
| `VISUALCI_FINISH_RUNS_WITHIN_SECONDS` | the workers: 240. After `SIGTERM`, a build's run has this long to finish before it stops and queues its build again for another worker (`domain::shutdown`); 0 (the default) stops at once. The workers' `terminationGracePeriodSeconds` must be longer: 300 |
| `VISUALCI_METRICS_TOKEN` | random, generated in the cluster (Secret `visualci-metrics-token`); never given to the renderers. Without it, metrics refuse every request |
| `VISUALCI_S3_ENDPOINT` | `https://<account>.r2.cloudflarestorage.com` (DocSpring Products account) |
| `VISUALCI_S3_BUCKET` | `visualci`. Its lifecycle rule `expire-proofs-1-day` (talira-ai/infra `terraform/cloudflare-products/visualci.tf`) deletes everything under `proofs/` a day after it's written, so no sweep removes a render's proofs: the app deletes them when the render finishes, and the rule clears any it leaves (an abandoned render, a failed delete) |
| `VISUALCI_S3_ACCESS_KEY_ID`, `VISUALCI_S3_SECRET_ACCESS_KEY` | an R2 token scoped to that bucket |
| `VISUALCI_GITHUB_APP_ID`, `VISUALCI_GITHUB_APP_PRIVATE_KEY_BASE64`, `GITHUB_CLIENT_ID`, `GITHUB_CLIENT_SECRET`, `VISUALCI_GITHUB_WEBHOOK_SECRET` | the VisualCI GitHub App (production refuses to boot without them) |
| `VISUALCI_STRIPE_SECRET_KEY`, `VISUALCI_STRIPE_WEBHOOK_SECRET` | payments; production refuses to boot without them or on a test key. The webhook endpoint is `https://api.visualci.com/webhooks/stripe` with `checkout.session.completed`, `checkout.session.async_payment_succeeded`, `customer.subscription.updated`, `customer.subscription.deleted`, `invoice.paid`, `invoice.payment_failed`, `charge.refunded`, `charge.dispute.created` and `charge.dispute.closed`; the key needs read access to Charges, Checkout Sessions and Invoices (refunds trace a charge to the pack it bought) |
| `VISUALCI_POSTMARK_SERVER_TOKEN` | transactional email through the "VisualCI" Postmark server (1Password `talira-cluster/visualci-postmark`); production refuses to boot without it. `VISUALCI_MAIL_FROM`, `VISUALCI_MAIL_REPLY_TO` and `VISUALCI_TEAM_EMAIL` (support@visualci.com, which forwards to DocSpring's Intercom: new feedback and sign-ups go there) |
| `VISUALCI_POSTMARK_WEBHOOK_SECRET` | the password in the Postmark server's bounce, spam complaint and delivery webhook URL (`https://postmark:<secret>@api.visualci.com/webhooks/postmark`), in the `visualci` vault. Without it the webhook answers 404, and bounced addresses keep getting mail. |
| `VISUALCI_WAITLIST` | `true`: sign-ups join the waitlist |
| `VISUALCI_*_HEARTBEAT_URL`, `_TOKEN` | the Gatus external endpoints the scheduled jobs push to (Monitoring, below) |
| `SENTRY_DSN` | the DSN of DocSpring Sentry's `visualci-prod-server` project (Secret `visualci-sentry`; 1Password `nathans-ai-agents/visualci-sentry-dsn`): every error the app logs (a 500, a failed job) goes there, tagged with `APP_ENV` and the build's commit. Unset, nothing is sent. Sentry's own `SENTRY_*` variables also work |

`VISUALCI_RENDERER_VERSION` is baked into both images from `docker/renderer.version`; don't set it.

The renderer takes `VISUALCI_API_URL=http://web.visualci.svc:5150` and `VISUALCI_RENDERER_TOKEN`.

GitLab is parked in app/: production sets none of its variables (`GITLAB_CLIENT_ID`, `GITLAB_CLIENT_SECRET`,
`VISUALCI_GITLAB_BOT_TOKEN`). `VISUALCI_GITLAB_HOOK_ADDRESSES` (default `34.74.90.64/28,34.74.226.0/24`, from
docs.gitlab.com/user/gitlab_com/, "IP range") are the addresses gitlab.com sends webhooks from: deliveries for
gitlab.com projects from anywhere else are refused.

Codeberg (sc-8518) takes five variables, all from the `visualci` 1Password vault:

| Variable | 1Password item, field |
|---|---|
| `FORGEJO_CLIENT_ID`, `FORGEJO_CLIENT_SECRET` | `visualci-codeberg-oauth-app`: `client_id`, `credential`. The sign-in application on Codeberg (owned by the bot, scopes `read:user read:repository`), redirect `https://app.visualci.com/auth/forgejo/callback` |
| `FORGEJO_HOOKS_CLIENT_ID`, `FORGEJO_HOOKS_CLIENT_SECRET` | `visualci-codeberg-hook-oauth-app`: `client_id`, `credential`. The application that adds a repository's webhook with its admin's one-time permission (`write:repository`), redirect `https://app.visualci.com/auth/forgejo-hooks/callback` |
| `VISUALCI_FORGEJO_BOT_TOKEN` | `visualci-codeberg-bot-token`: `credential`. The bot's access token (`write:repository`, `write:issue`, `read:user`), for statuses, comments and the hourly sync |

Production leaves `VISUALCI_FORGEJO_SIGN_IN` unset (off), so no Codeberg sign-in is offered: VisualCI offers GitHub and GitLab, and other forges only on request (12 Dec 2026). Everything above stays configured for the people who already signed in with Codeberg.

The bot's own sign-in is `visualci-codeberg-bot-login`. `VISUALCI_FORGEJO_URL` stays at its default,
`https://codeberg.org`.

What the bot's account (`visualci`) and its organization (`visualcihq`) may host is set by Codeberg's
[Terms of Use](https://codeberg.org/Codeberg/org/src/branch/main/TermsOfUse.md):

- Never push a project written mostly by an AI agent there (§2(1)7 bans those and names Claude). The live end-to-end
  repository is a small fixture: `visualci.yml`, one checked-in PDF or PNG, a short Forgejo Actions workflow and a
  licence.
- Repositories are public: private ones are only for what a free software project needs (§2(1)2).
- Profiles say what the account does and nothing promotional (§4(3)).
- Test the larger paths (the sync, renames, unlinking) against a self-hosted Forgejo container, never on Codeberg.

## Network

- visualci.com: the Cloudflare Worker `visualci-site` (DocSpring Products account) with static assets, on the zone
  route `visualci.com/*` (`frontend/site/wrangler.jsonc`). CI's site job deploys it on main, before the app,
  with the repo secret `CLOUDFLARE_API_TOKEN` and variable `CLOUDFLARE_ACCOUNT_ID` (1Password
  `nathans-ai-agents/visualci-cloudflare-workers-ci-token`). A request with `Accept: text/markdown` for a docs page is
  rewritten to its `.md` by a URL rewrite rule on the zone (talira-ai/infra).
- Ingress: the `products-cluster` Cloudflare tunnel (DocSpring Products account) → Contour → web:5150, for
  `app.visualci.com`, `api.visualci.com` and `mcp.visualci.com`. The app routes by `Host` (`VISUALCI_SITE_URL`,
  `VISUALCI_APP_URL`, `VISUALCI_API_URL` and `VISUALCI_MCP_URL`; `app/src/http/hosts.rs`); any other host, like the
  renderers' `web.visualci.svc`, gets every path.
- GitHub sign-in: the GitHub App's callback is `https://app.visualci.com/auth/github/callback`. The App needs
  Checks and Pull requests (write: VisualCI's PR comment), Metadata and Email addresses (read) on repositories and Members (read) on
  organizations, and subscribes to `pull_request`, `member`, `membership`, `organization` and `team` (access follows
  repository permission; see "Access and forges" in design.md). Its webhook is `https://api.visualci.com/webhooks/github`.
- web egress: Postgres, R2 (HTTPS), api.github.com and github.com, gitlab.com, api.stripe.com, and any public HTTPS
  address (self-managed GitLab instances, which organizations add). The app itself refuses private, loopback and
  link-local addresses for forge calls, follows no redirects and caps their time and size (`app/src/forge/outbound.rs`).
- worker and scheduler egress: Postgres, R2, api.github.com, gitlab.com, any public HTTPS address (self-managed GitLab), api.cloudflare.com
  (gallery purges), the Gatus heartbeats.
- renderer egress: web:5150 and R2 only. No Tailscale, no cluster DNS beyond web, no metadata service.

## Public galleries

- A Cloudflare Cache Rule on visualci.com makes `app.visualci.com/g/*` cacheable with the origin's TTL (a day), with
  Tiered Cache on (talira-ai/infra).
- A Request Header Transform Rule drops `Origin` on `app.visualci.com/g/*` before the cache (talira-ai/infra
  `visualci-galleries.tf`). Cloudflare otherwise keeps a separate copy for each `Origin`, and a purge by URL (the
  worker's, sent without one) clears only the copy without it, so embedded galleries kept showing stale items.
- `VISUALCI_CLOUDFLARE_ZONE_ID` and `VISUALCI_CLOUDFLARE_PURGE_TOKEN` (1Password `talira-cluster/visualci-cloudflare-app-purge-token`,
  made by Terraform; Cache Purge on visualci.com only) let the worker purge changed gallery URLs. Without them nothing
  is purged and the cache runs out after a day.

## Onboarding events

Every minute the scheduler queues `PostOnboardingEvents`, and a worker posts each step a new organization takes
(sign-up, the GitHub App installed or removed, first project, token, build and review, failed builds on new projects)
and each sign that someone is stuck (no project 30 minutes after signing up; no build in any of an organization's
projects two hours after its first, one post naming them all; a build stuck processing or receiving) to
`VISUALCI_ONBOARDING_WEBHOOK_URL`, Fleetlayer's `visualci-onboarding` channel, where the onboarding agent listens
(`app/src/onboarding.rs`). Staff and the demo send nothing, and no event names a person. The "VisualCI onboarding
events" heartbeat fails when the sweep fails or an event waited 10 minutes for the webhook: check the workers' logs
(the workers need the webhook URL and heartbeat token, not only the scheduler) and
`SELECT key, attempts, last_error FROM onboarding_events WHERE sent_at IS NULL`.

## Image previews

Each image's average colour and ThumbHash (`blobs.color`, `blobs.thumbhash`; sc-10575) are worked out when processing
first decodes its file, and every minute the scheduler queues `blobs.previews` (`app/src/jobs/blob_previews.rs`), which
fills in the rest: the images stored before previews existed (walking snapshots down from the newest, once), any
newer one processing didn't decode, and the PDF page images a document's thumbnail can be (its first page and its
changed ones; sc-11495), which nothing else decodes. A file that can't be read gets empty values and isn't tried again. The
"VisualCI image previews" heartbeat (`VISUALCI_BLOB_PREVIEWS_HEARTBEAT_URL`) fails after three failed runs in a row,
or when a snapshot stored over an hour ago is still past where the job has got to: check the worker's logs for
`blobs.previews`. Where it has got to is in the cache (`blob-previews:2:below`, `blob-previews:2:above`); deleting both
starts it again from the newest snapshot, which only rereads ranges that have previews already.

## Project webhooks

A project with a webhook (`webhook_url` and `webhook_secret` in its settings) gets its builds' events posted there:
`build.waiting` and `build.completed` (`app/src/domain/project_webhooks.rs`). Each is a row in `webhook_deliveries`,
sent by the `DeliverWebhooks` job (`app/src/jobs/project_webhooks.rs`) as soon as it's queued and every minute after,
signed with the secret (HMAC-SHA256, `X-VisualCI-Signature-256`, as GitHub's), to the host's public address only, and
tried five times (after 1, 5, 30 and 120 minutes) until the endpoint answers 2xx. The secret is encrypted with
`APP_KEY`: a new key leaves every project's webhook unable to sign, so each project sets its secret again. The
"VisualCI project webhooks" heartbeat (`VISUALCI_PROJECT_WEBHOOKS_HEARTBEAT_URL`) fails when a delivery has been due
for half an hour without an attempt, so the job isn't running; a team's endpoint being down never fails it. Check the
workers' logs and `SELECT id, project_id, event, attempts, last_error FROM webhook_deliveries WHERE state = 'pending'
ORDER BY due_at`.

## Monitoring

Gatus (talira-ai/infra `k3s/resources/gatus/internal.yaml`, applied by talira infra) checks
`https://api.visualci.com/status` every minute and alerts to Matrix `#infrastructure-alerts`, where an agent listens.
`[STATUS] == 200` on every check. One line per field: the condition, what a red check means, and what to do.

- `render_stall_seconds < 300`: renders have been queued 5 minutes with none finishing. The renderers stopped polling,
  all crashed, or their verify jobs aren't running: check the renderer pods' logs and restarts, then the workers. A
  backlog the renderers are working through (an outreach replay's hundreds of renders) keeps it near a render's few
  seconds, so it doesn't page (9 Dec 2026).
- `oldest_render_seconds < 2700`: a render queued for 45 minutes. Renders finish, but this one isn't claimed: check
  `renders_queued`, the renderers' logs for the render's project, and whether a large backlog is still draining.
- `oldest_processing_seconds < 600`: a build processing for 10 minutes on its own (a healthy one takes seconds). A
  worker is stuck or there are too few of them: check the worker pods, then `visualci-app queue:failed`; the builds
  sweep runs a build again 3 minutes after its last progress. Builds waiting for something expected aren't counted,
  and each one's age starts when its wait ends: a pull request's build waiting for its base branch's build of the
  suite (next line), a build waiting for its own renders (`builds_waiting_for_renders`; a stuck render shows in the
  two render checks), and a CI subset build waiting up to 30 minutes for the branch's previous build of the suite
  (`builds_waiting_for_previous`).
- `oldest_waiting_for_base_seconds < 4500`: a pull request's build has waited 75 minutes for its base branch's build.
  A waiting build stops waiting an hour after it came in and the sweep runs it again within 3 minutes, so the sweep or
  the scheduler stopped: check them as for `oldest_receiving_seconds`. Under an hour is a slow CI run on the base
  branch, which is expected; a base build that's stuck shows in `oldest_receiving_seconds` or
  `oldest_processing_seconds`.
- `oldest_receiving_seconds < 7200`: a build still receiving after two hours. The builds sweep (every minute) fails
  one after an hour without uploads, so the sweep or the scheduler stopped: check the scheduler pod and the
  "Abandoned builds" heartbeat. Under two hours is a normal abandoned upload waiting for the sweep.
- `oldest_forge_sync_seconds < 7200`: a GitHub-derived membership unchecked for two hours. The hourly forge sync
  stopped or keeps failing: check the "Forge access sync" heartbeat and the scheduler's logs.
- `oldest_repository_check_seconds < 172800`: a linked GitHub repository two days without its daily check
  (visibility, licence and default branch; a never-checked one counts from its project's creation). The hourly sync
  checks eight at a time within its budget and logs `forge sync: daily repository checks` with `checked` and `left`
  each run: a `left` that doesn't fall means the checks can't keep up.
- `oldest_repository_check_failure_seconds < 172800`: a linked repository whose daily check has errored for two days
  (GitHub failing for it, the App's access gone). It's retried hourly for a day, then daily, after every other check.
  Find it with `SELECT id, slug, repository_url, repository_check_failed_since FROM projects WHERE
  repository_check_failed_since IS NOT NULL ORDER BY 4`, and its error in the logs ("couldn't check a project's
  repository", by `project_id`).
- `empty_groups == 0`: a build reads a group of snapshots from another build that has no rows for it: lost data.
  Run `visualci-app groups:check` for the builds named, and find what deleted the rows before fixing the build.
- `live_listener != stale`: the web pod's LISTEN connection stopped hearing its own probes, so open pages and
  `--wait` hear nothing. Restart the web pod named in the logs, then look for the database connection drop.
- `stalled_repository_import_seconds < 600`: a repository pick with no progress for 10 minutes. The worker stopped or
  the job died: check the worker pods and `queue:failed`.
- `oldest_sign_in_sync_seconds < 120`, twice in a row: a GitHub sign-in's repository listing waiting two minutes. The
  `sign-in` queue's worker (worker-sign-in) is stuck or gone: restart it.
- `oldest_bundle_unpack_seconds < 600`, twice in a row: an unpack job waiting 10 minutes on the `bundles` queue with
  no worker taking it, and its build waiting with it. The `bundles` queue's worker (worker-bundles) is stuck, gone or far behind: check
  it, and restart it if it's stuck.
- `deleted_project_purge_overdue_seconds < 86400` ("Deleted project purges (/status)", in talira-ai/infra
  `k3s/resources/gatus/internal.yaml`: internal Gatus, tailnet only), every 5 minutes, twice in a row: a deleted project a day past its
  7-day restore window and not purged, so its data outlives the promise. (`oldest_deleted_project_unpurged_seconds`
  is the raw age, under 7 days by design while projects wait to be purged.) The queued purge and the daily 02:00 sweep both stopped: check
  `queue:failed` and the scheduler, then purge it.
- `forge_posts_failed == 0`: checks and pull request comments GitHub refused until their retries ran out, still in
  `failed_jobs`; a pull request then waits for a check or comment that never comes. Read the job's error with
  `queue:failed`: a 404, 410 or 422 on a comment is a pull request that can't take one (gone, locked), and a 403 or
  422 on a check is usually the GitHub App's permissions or a check GitHub won't accept. Once fixed, `queue:retry
  <uuid>` posts it again; when a newer post has already brought the pull request up to date, or it can never post,
  `queue:forget <uuid>`. Both take the job's UUID (`failed_jobs.job_id`, the payload's `id`), not the row's numeric
  `id`: given that, they say no failed job has it, though the row is still there. Either clears the check, and it
  doesn't clear by itself. The metric `visualci_forge_posts_failed_24h` still counts the last 24 hours' failures, for
  infra's alert on new ones.
- `oldest_access_recheck_seconds < 5400`: someone a webhook queued for an access recheck has waited 90 minutes. The
  debounced recheck takes them in about 2 minutes and the hourly forge sync anyway, so both stopped: check the
  worker and the forge sync heartbeat.
- `oldest_deferred_webhook_seconds < 600`, twice in a row: a GitHub delivery held over its installation's rate limit
  has waited 10 minutes. The drain (every minute) stopped, or one installation is flooding: check the scheduler and
  which installation the deferred rows belong to.
- `github_hook_addresses_seconds >= 0` and `< 7200`: GitHub's webhook source addresses weren't refreshed for two
  hours (`-1`: never read), so new GitHub addresses would be refused. The five-minute refresh is failing: check the
  scheduler's logs for `RefreshGithubHookAddresses` and that `api.github.com/meta` answers.
- `webhook_addresses_suspect` is empty (`len([BODY].webhook_addresses_suspect) == 0`): in the last full hour, a forge
  refused five or more deliveries that looked real (this App's id, a UUID delivery id and an event it receives, or a
  project's secret) from one /24 or /48 for coming from outside its webhook addresses, and none was accepted, so it
  probably sends from somewhere new. For `gitlab`: compare `VISUALCI_GITLAB_HOOK_ADDRESSES` with
  docs.gitlab.com/user/gitlab_com/ ("IP range"), update it and restart web. For `github`: check
  `github_hook_addresses_seconds` and that `api.github.com/meta`'s `hooks` hold the senders in the `webhook refused` log
  lines. Refusals are counted in `visualci_webhooks_refused_total{forge}`.
- `platform_addresses_seconds >= 0` and `< 172800`: OpenAI's published egress ranges weren't refreshed for two days
  (`-1`: never read), so agent platforms' address checks run on old ranges. The hourly refresh is failing: check its
  heartbeat ("Platform addresses") and the scheduler's logs.

Fields with no alert, and why:

- `renders_queued`, `builds_processing`, `builds_waiting_for_base`, `live_streams_open`, `last_render_seconds_ago`: load,
  not failure; the ages above alert on the same problems without paging on a busy hour or a quiet night.
- `forge_posts_retrying`: posts still retrying, which most often succeed; the ones that don't show in
  `forge_posts_failed`.
- `gallery_purges_failed`: a 7-day count, so one failure would hold a check red for a week; it's a Prometheus warning
  (`k3s/resources/visualci/podmonitors.yaml`) instead.
- `oauth_registrations_refused_last_hour` and `oauth_platform_unverified_used_today`: refused registrations are the
  limits doing their job; they're for investigating a report, and a limit that needs raising shows as a support
  request first.
- `commit`, `ok`: what's deployed, and that the body was built.

- The CNPG backup heartbeat, as Talira's.
- The scheduler (`schedule:work`; `app/src/console/mod.rs` and the `schedule.job` calls next to each job) runs these,
  each pushing its result to its own Gatus external endpoint (`VISUALCI_<NAME>_HEARTBEAT_URL` and `_TOKEN`), which
  alerts on a failed run and on a run that doesn't come:
  - every minute, the builds sweep (`BUILDS_EXPIRE`, "VisualCI / Abandoned builds"): fails CI builds that received
    nothing for their project's `receive_timeout_minutes` (60 by default) as timed out and concludes their checks,
    finishes local builds quiet for an hour as subsets, closes idle local builds and runs stuck ones again;
    `oldest_receiving_seconds` on `/status` stays under two hours while it runs. A project's new build also expires
    its own abandoned ones, the GitHub App's `workflow_run` webhook closes a build at once when the GitHub Actions
    run sending it (its `job_url`) is cancelled, fails or times out, and a CI job that fails can close its build
    itself (`POST /api/v1/builds/{id}/abort`);
  - hourly, the forge sync (`FORGE_SYNC`, "VisualCI / Forge access sync"): rechecks every GitHub-derived membership,
    unlinks projects whose linker lost the repository and closes deleted branches; `oldest_forge_sync_seconds` on
    `/status` also catches a person left unchecked;
  - hourly, the GitLab sync (`GITLAB_SYNC`, "VisualCI / GitLab sync", `forge::gitlab_sync`): recomputes every
    GitLab-derived membership from each bot-linked project's members, unlinks projects whose bot or linker lost access,
    dispatches merges whose webhook was missed and closes deleted branches. It changes nobody's access unless every
    project answered. It fails on a database error, when GitLab refuses or `VISUALCI_GITLAB_BOT_TOKEN` is unset, and
    from 30 days before the bot's token expires (see [Rotating the GitLab bot's token](#rotating-the-gitlab-bots-token)).
    A 5xx or no answer from GitLab is left to the next run, and two in a row fail it: Gatus allows 3 hours between
    pushes for this;
  - hourly at :45, the Forgejo sync (`FORGEJO_SYNC`, "VisualCI / Forgejo sync", `forge::forgejo_sync`): queues a
    recheck for each Codeberg sign-in on the `low` queue, spread over the next 50 minutes (each one refreshes that
    person's token and recomputes their Forgejo memberships; Codeberg takes about 8 s to list their repositories), follows each bot-linked
    repository's renames and visibility, unlinks repositories the bot can no longer write to, dispatches merges whose
    webhook was missed and closes deleted branches. Fails when Codeberg or the database can't answer or
    `VISUALCI_FORGEJO_BOT_TOKEN` is unset. Organizations' own Forgejos are synced in the same run, and one that doesn't
    answer is only logged;
  - hourly at :30, the sync of organizations' own GitLabs (`GITLAB_INSTANCES_SYNC`, "VisualCI / GitLab instances sync",
    `forge::gitlab_sync::sync_instances`): the same, for projects linked with their own access token, and the emails to
    an organization's admins 14 and 2 days before a project's token expires. A GitLab that doesn't answer changes
    nothing on it and is logged, never alerted: it's the organization's. Fails on the database or the email queue;
  - every ten minutes, webhook redelivery (`WEBHOOK_REDELIVERY`, "VisualCI / Webhook redelivery"): asks GitHub to
    deliver again what it failed to deliver; hourly, the platform addresses refresh (`PLATFORM_ADDRESSES`,
    "VisualCI / Platform addresses"): reads OpenAI's published egress ranges;
  - every five minutes, email delivery (`EMAILS`); every minute, sign-up notices (`SIGNUPS`) and the live-update check
    (`LIVE`); daily, device sign-in pruning (`DEVICE_PRUNE`);
  - daily at 03:00 UTC, image retention (`retention:prune`, `RETENTION`); at 04:00, the groups check (`groups:check`,
    `GROUPS_CHECK`); at 05:00, the demo reset (`demo:reset`, `DEMO`); at 06:00, the credit override reminders
    (`credits:override-reminders`, `CREDIT_OVERRIDES`, "VisualCI / Credit override reminders"): emails the admins of
    organizations whose credit override ends within a week, once per end date.
- Render metrics: `/internal/renderer/metrics` (cluster-internal host, `VISUALCI_METRICS_TOKEN`; the renderer token is refused), Prometheus text, scraped by
  the PodMonitor visualci-renders. Each web pod reports the same database's numbers: aggregate those with `max`, not `sum`. The exceptions are `visualci_mcp_tool_timeouts_total{tool}` and `visualci_mcp_tool_busy_total{tool}` (calls answered busy because every MCP slot was taken), per-process counters: aggregate them with `sum` (`increase()` handles the resets on each deploy); talira infra's VisualCIMcpToolTimeouts alerts when one tool's count rises by more than 3 in an hour.
- VisualCIRendersFailing (talira infra's alert on `visualci_renders_finished_24h{state="failed",fault="renderer"}`,
  the renderer's own failures: timeouts, crashes, out of memory): read the failed renders' `error` and
  `made_by_build_id` first. A PDF that can't be read or drawn is the input's fault (`fault="input"`, `renders.fault`):
  its snapshot tells the person, and it doesn't page anyone. A PDF with no pages isn't a failure at all. Failures spread over many builds and PDFs after a renderer release
  point at the renderer: roll it back. 404s fetching a source PDF on base redraws (a render no snapshot of its build
  holds as its head) after a renderer version bump are not the renderer: a PDF whose fingerprint was already drawn is
  never uploaded, and before 6 Dec 2026 its redraw used that missing file instead of the stored copy an earlier render
  used (`renders::stored_copy`). A build needing the render again redraws it from the stored copy.
- Render claims: `visualci_render_claim_seconds` (a histogram of how long each claim took, handed out or not) and
  `visualci_render_claims_total{organization}` (renders handed out, by organization id) are per-process too: aggregate
  with `sum`. talira infra's VisualCIRenderClaimsSlow alerts when
  `histogram_quantile(0.95, sum by (le) (rate(visualci_render_claim_seconds_bucket[10m]))) > 1` for 10 minutes: claims
  take about 4 ms and run one at a time (`renders::claim`), so a slow one holds up every renderer. When two
  organizations queue at once, `increase(visualci_render_claims_total[10m])` shows them taking turns.
- What's deployed: `curl -s https://api.visualci.com/status` gives the app's `commit`,
  and `curl -s https://visualci.com/version.txt` the static site's.
- Renderer liveness restarts a renderer that stopped polling.

## Rotating the GitLab bot's token

VisualCI's GitLab bot (`visualci` on gitlab.com) posts commit statuses and merge request notes, adds webhooks and runs
the hourly GitLab sync with a personal access token, `VISUALCI_GITLAB_BOT_TOKEN`. GitLab caps those at a year (the
first was made on 10 Dec 2026, sc-8634). From 30 days before it expires, the "VisualCI / GitLab sync" heartbeat fails
with the date. When it has expired, every GitLab project stops getting statuses and notes. To replace it:

1. Sign in to gitlab.com as the bot (1Password `visualci-gitlab-bot-login` in the `visualci` vault).
2. **Edit profile → Access tokens → Add new token**: name `VisualCI production <year>`, the latest expiry allowed,
   scope `api` only.
3. Paste it into 1Password `visualci-gitlab-bot-token` → `credential`, and note the expiry date in the item.
4. Ask talira infra to roll it out: the secret reaches the web pods, every worker, the scheduler and migrate, which
   need a restart to read it.
5. Once the next hourly run's heartbeat passes, revoke the old token on the same GitLab page.

## Commands

Run in a web pod (`visualci-app <command>`):

- `retention:prune`, `groups:check`, `demo:reset`: what the scheduler runs daily, now.
- `blobs:check`: confirm every blob a snapshot needs (source files, page images, diff overlays) is in the store. Read-only, one request per blob; it lists the first 20 missing and fails if any are.
- `org:set-credits --org <slug> --credits <n> [--until <YYYY-MM-DD>] [--label "<what the billing page shows>"]
  --reason "<why>"`: raise an organization's monthly credits until that day (UTC, inclusive), or with no end date when
  `--until` is left out (until staff change it); `--clear --reason` ends it now. Recorded in `credit_override_audit` as `console`.
- `credits:override-reminders`: what the scheduler runs daily, now.
- `screenshots:seed`: fills an empty database with the fixed dataset VisualCI's own screenshots are taken against (CI and development).

- Staff commands (`app/src/console/staff.rs`), each safe to run again with the same arguments:
  - `user:set-staff --email <address> --staff <true|false>`: make someone staff (the admin MCP endpoint and the staff
    pages), or not. Taking it away also revokes their OAuth connections that hold the `admin` scope.
  - `org:add-member --org <slug> --user <email or forge login> [--role admin|member|read]`: add an existing user to an
    organization, or change their role there (`member` by default), as staff: `memberships.source = staff`, which a
    forge's sync never changes. Someone new to the organization gets the joined email.
  - `org:set-plan --org <slug> --plan <free|team|staff>`: put an organization on a plan by hand. Team set here is
    comped (nobody is billed); Staff is unlimited and only for DocSpring's own organizations.
  - `github:link-installation --installation <id> --org <slug> --account-id <id> --account-login <login>
    --account-type <Organization|User> [--set-up-by <email or GitHub login>] --reason "<why>"`: record a GitHub App
    installation as set up for an organization, as setting it up in the app does, for an organization made by hand
    (`gh api orgs/<login>` gives the account's `id`). It refuses one set up for another organization, and writes an
    `admin_audit` row.
  - `project:grant-open-source --project <org/slug> --reason "<why>" [--revoke]`: count a project as open source when
    its licence file is prose the check can't read word for word but a person found only OSI licences in it (zint's
    LICENSE). It counts while the repository is public, checks keep it, and withdrawal still wins; `--revoke` takes it
    back. The reason shows on the project. Writes an `admin_audit` row. The admin MCP's `set_open_source_granted` does
    the same. VisualCI's coordinator grants its own demos; customers' projects go through the coordinator.
  - `org:delete --org <slug>`: delete an empty organization (a test or a mistake) and its Stripe customer. It refuses
    one with projects, a subscription, or any Stripe subscription or invoice.
  - `stripe:setup`: create or update the Stripe products, prices and customer portal configuration (the app also does
    this the first time it needs them): for checking a new Stripe account, or a price change before anyone pays.
