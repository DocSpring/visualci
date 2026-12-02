# Deploying VisualCI

VisualCI runs on the products cluster (Hetzner k3s, managed in `talira-ai/infra`), in its own namespace `visualci`,
following the cluster's per-product rules (infra's AGENTS.md): default-deny NetworkPolicies, its own CloudNativePG
cluster with its own R2 backups, its own R2 bucket and token, secrets from 1Password through external-secrets.

CI (`.github/workflows/ci.yml`) builds `ghcr.io/docspring/visualci-server` and `ghcr.io/docspring/visualci-renderer`
on every push to main and, when the repository variable `DEPLOY_ENABLED` is `true`, commits both digests to
`talira-ai/infra` `k3s/resources/visualci/kustomization.yaml` with the `INFRA_DEPLOY_KEY` secret (a write deploy key
on talira-ai/infra). The kustomization needs these lines for `scripts/ci/set_digests.py`:

```yaml
# visualci commit: 0000000000000000000000000000000000000000
images:
  - name: ghcr.io/docspring/visualci-server
    digest: sha256:0000000000000000000000000000000000000000000000000000000000000000
  - name: ghcr.io/docspring/visualci-renderer
    digest: sha256:0000000000000000000000000000000000000000000000000000000000000000
```

The ghcr packages are private: the namespace needs a pull secret (or make the packages public: the code will be open
source).

## Workloads

| Workload | Image and command | Node | Resources | Probes |
|---|---|---|---|---|
| web | server, `start` (port 5150) | products-1 | 250m / 512Mi | readiness and liveness `GET /_health` |
| worker | server, `start --worker` | products-1 | 500m / 1Gi (diffs decode two page images at once) | none over HTTP; `/status` covers it (below) |
| renderer | renderer (no args) | render-1 only: toleration `talira.ai/untrusted=true:NoSchedule`, `runtimeClassName: gvisor`, `automountServiceAccountToken: false` | 1 CPU / 1.5Gi each, 2 replicas on the cx23 (scale with the node) | liveness: `test $(( $(date +%s) - $(stat -c %Y /tmp/heartbeat) )) -lt 60` (touched after every poll) |
| migrate | server, `db migrate`, a pre-sync Job (or `DB_AUTO_MIGRATE=true` on web while there's one replica) | products-1 | | |
| postgres | CloudNativePG, 1 instance, Postgres 17, 10Gi local-path, WAL + base backups to the `visualci-backups` R2 bucket | products-1 | 250m / 1Gi | |

web and worker tolerate `talira.ai/products=true:NoSchedule` and select `talira.ai/role=products`.

## Environment

| Variable | Value |
|---|---|
| `DATABASE_URL`, `QUEUE_URL` | the CNPG app login (same value) |
| `JWT_SECRET` | random, generated in the cluster |
| `HOST`, `PUBLIC_URL` | `https://visualci.com` |
| `RENDERER_TOKEN` | random, generated in the cluster; the same value in the renderer's `VISUALCI_RENDERER_TOKEN` |
| `METRICS_TOKEN` | random, generated in the cluster (Secret `visualci-metrics-token`); the web pods and the metrics scraper only, never the renderers. Optional elsewhere: without it, metrics refuse every request |
| `S3_ENDPOINT` | `https://<account>.r2.cloudflarestorage.com` (DocSpring Products account) |
| `S3_BUCKET` | `visualci` |
| `S3_ACCESS_KEY_ID`, `S3_SECRET_ACCESS_KEY` | an R2 token scoped to that bucket |
| `GITHUB_APP_ID`, `GITHUB_APP_PRIVATE_KEY_BASE64`, `GITHUB_CLIENT_ID`, `GITHUB_CLIENT_SECRET` | the VisualCI GitHub App (optional: without them there's no GitHub sign-in or checks) |
| `VISUALCI_GITLAB_CLIENT_ID`, `VISUALCI_GITLAB_CLIENT_SECRET` | optional: GitLab sign-in, VisualCI's OAuth application on gitlab.com (scopes `read_user read_api`, redirect `https://app.visualci.com/auth/gitlab/callback`), owned by the bot account (1Password `visualci/visualci-gitlab-oauth-app`, fields `client_id` and `credential`). Without them there's no GitLab |
| `VISUALCI_GITLAB_BOT_TOKEN` | the VisualCI bot user's personal access token on gitlab.com (`api` scope; 1Password `visualci/visualci-gitlab-bot-token`, field `credential`). Customers invite the bot to a project as a Developer (statuses, merge request notes, access checks) or a Maintainer (VisualCI also adds the webhook). It lasts at most a year: `forge:sync`'s heartbeat fails 30 days before it expires |
| `VISUALCI_SECRETS_KEY` | 32 random bytes, base64 (1Password `visualci/visualci-secrets-key`, field `credential`): derives each project's GitLab webhook secret. Generated in 1Password, never in the cluster, so a rebuilt cluster derives the same secrets |
| `STRIPE_SECRET_KEY`, `STRIPE_WEBHOOK_SECRET` | optional: payments. The webhook endpoint is `https://api.visualci.com/webhooks/stripe` with `checkout.session.completed`, `customer.subscription.updated`, `customer.subscription.deleted`, `invoice.paid` and `invoice.payment_failed` |
| `VISUALCI_POSTMARK_SERVER_TOKEN` | optional: transactional email through the "VisualCI" Postmark server (1Password `talira-cluster/visualci-postmark`), from notifications@visualci.com. Each new piece of feedback is emailed to support@visualci.com, which forwards to DocSpring's Intercom; `cargo loco task feedback:notify` sends any left behind |

`RENDERER_VERSION` is baked into both images from `docker/renderer.version`; don't set it.

The renderer takes `VISUALCI_API_URL=http://web.visualci.svc:5150` and `VISUALCI_RENDERER_TOKEN`.

## Network

- visualci.com: the Cloudflare Worker `visualci-site` (DocSpring Products account) with static assets, on the zone
  route `visualci.com/*` (`server/frontend/site/wrangler.jsonc`). CI's site job deploys it on main, before the server,
  with the repo secret `CLOUDFLARE_API_TOKEN` and variable `CLOUDFLARE_ACCOUNT_ID` (1Password
  `nathans-ai-agents/visualci-cloudflare-workers-ci-token`). A request with `Accept: text/markdown` for a docs page is
  rewritten to its `.md` by a URL rewrite rule on the zone (talira-ai/infra).
- Ingress: the `products-cluster` Cloudflare tunnel (DocSpring Products account) → Contour → web:5150, for
  `app.visualci.com`, `api.visualci.com` and `mcp.visualci.com`. The server routes by `Host` (`settings.hosts`,
  overridable with `SITE_URL`, `APP_URL`, `API_URL` and `MCP_URL`); any other host, like the renderers'
  `web.visualci.svc`, gets every path.
- GitHub sign-in: the GitHub App's callback is `https://app.visualci.com/auth/github/callback`. The App needs
  Checks and Pull requests (write: VisualCI's PR comment), Metadata and Email addresses (read) on repositories and Members (read) on
  organizations, and subscribes to `pull_request`, `member`, `membership`, `organization` and `team` (access follows
  repository permission; see "Access and forges" in design.md). Its webhook is `https://api.visualci.com/webhooks/github`.
- web egress: Postgres, R2 (HTTPS), api.github.com and github.com, gitlab.com, api.stripe.com, and any public HTTPS
  address (self-managed GitLab instances, which organizations add). The server itself refuses private, loopback and
  link-local addresses for forge calls, follows no redirects and caps their time and size (`server/src/forge/outbound.rs`).
- worker egress: Postgres, R2, api.github.com, gitlab.com, any public HTTPS address (self-managed GitLab), api.cloudflare.com
  (gallery purges).
- renderer egress: web:5150 and R2 only. No Tailscale, no cluster DNS beyond web, no metadata service.

## Public galleries

- A Cloudflare Cache Rule on visualci.com makes `app.visualci.com/g/*` cacheable with the origin's TTL (a day), with
  Tiered Cache on (talira-ai/infra).
- `VISUALCI_CLOUDFLARE_ZONE_ID` and `VISUALCI_CLOUDFLARE_PURGE_TOKEN` (1Password `talira-cluster/visualci-cloudflare-app-purge-token`,
  made by Terraform; Cache Purge on visualci.com only) let the worker purge changed gallery URLs. Without them nothing
  is purged and the cache runs out after a day.

## Monitoring

- Gatus on `https://api.visualci.com/status`: `[STATUS] == 200`, `[BODY].oldest_render_seconds < 900`,
  `[BODY].oldest_processing_seconds < 1800`, `[BODY].oldest_unnotified_feedback_seconds < 3600` (feedback not yet emailed to support; 0 without email), `[BODY].oldest_unnotified_signup_seconds < 3600` (a new sign-up the team wasn't told about; the email goes when the person answers "How did you hear" or ten minutes after sign-up), `[BODY].oldest_forge_sync_seconds < 7200`, `[BODY].oldest_receiving_seconds < 7200` (a GitHub-derived membership not rechecked by the hourly `forge:sync`). A stuck renderer shows as an old queued render; a stuck worker as a build
  stuck processing. Alerts go where the cluster's go, with an agent listening.
- The CNPG backup heartbeat, as Talira's.
- Abandoned builds (`builds:expire`, a CronJob every 10 minutes) fail builds that have received nothing for an hour
  and conclude their checks; it pushes "VisualCI / Abandoned builds" (`VISUALCI_BUILDS_EXPIRE_HEARTBEAT_URL` and
  `_TOKEN`), and `oldest_receiving_seconds` on `/status` stays under two hours while it runs. A project's new build
  also expires its own abandoned ones.
- Forge access (`forge:sync`, the hourly CronJob visualci/forge-sync) rechecks every GitHub-derived membership and
  pushes its result to the Gatus external endpoint "VisualCI / Forge access sync" (`VISUALCI_FORGE_SYNC_HEARTBEAT_URL`
  and `_TOKEN`), which alerts on a failed run (someone GitHub couldn't check) and on two hours with none. The job
  itself fails only when the sync can't run, since a failed CronJob holds deploys; `oldest_forge_sync_seconds` on
  `/status` also catches a person left unchecked.
- Image retention (`retention:prune`, a daily CronJob at 03:30 UTC) pushes its result to the internal Gatus endpoint
  "VisualCI / Image retention", which alerts on a failed run and on a day with none.
- Render metrics: `/internal/renderer/metrics` (cluster-internal host, `METRICS_TOKEN`; the renderer token is refused), Prometheus text, scraped by
  the PodMonitor visualci-renders. Each web pod reports the same database's numbers: aggregate with `max`, not `sum`.
- What's deployed: `curl -s https://api.visualci.com/status` gives the server's `commit` (it also serves the app),
  and `curl -s https://visualci.com/version.txt` the static site's.
- Renderer liveness restarts a renderer that stopped polling.

## Tasks for staff

Run in a web pod (`visualci-server task ...`):

- `user:set-staff email:<address> staff:true`: lets a user grant the `admin` scope and use `/mcp/admin` and the staff
  feedback page.
- `org:add-member org:<slug> user:<email or GitHub login> role:<admin|member|read>`: adds someone as staff
  (`source = staff`), which GitHub's access sync never changes.
- `forge:sync`: rechecks everyone's GitHub-derived access now (the CronJob runs it hourly).
- `org:delete org:<slug>`: deletes an empty organization and its Stripe customer; refuses one with projects, a
  subscription or any invoice.
- `stripe:setup`, `feedback:notify`, `org:set-plan`: see their descriptions (`visualci-server task`).

