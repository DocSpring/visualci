---
title: Environment variables
description: Every environment variable VisualCI's server reads: its settings, the framework's and the OAuth server's, with their types, defaults and which ones production needs.
---

<!-- Generated from app/src/config.rs: edit the settings there, then run app/'s tests with VISUALCI_GOLDEN_UPDATE=1. -->

The server reads its settings from environment variables. VisualCI's own all start with `VISUALCI_`; the framework's and the OAuth server's keep their own names. Set them for every process (`serve`, `queue:work`, `schedule:work` and `migrate`); [Self-hosting](/docs/self-hosting/) says which ones a first server needs. `app/.env.example` in the repository lists the same variables as a file to fill in.

The server refuses to start when a required variable is missing or any variable has a value its type can't take, and lists every such problem at once. With `APP_ENV=production` the variables marked *required in production* are required too. At startup it logs the settings it runs with, secrets masked, and warns about each `VISUALCI_` variable it doesn't read, naming the closest one it knows: a typo, or a setting that was renamed. The CLI's variables (`VISUALCI_TOKEN`, `VISUALCI_PROJECT` and the rest) are ignored.

A boolean takes `true` or `false` (or `1`/`0`, `yes`/`no`, `on`/`off`). An empty value, or `null`, is the same as not setting the variable.

## Blob storage

S3-compatible storage for uploads, rendered pages and diff images: R2 in production, RustFS or MinIO in development and CI. The app doesn't start without its endpoint, bucket and keys: production never uses a dev store.

| Variable | Type | Default | Description |
| --- | --- | --- | --- |
| `VISUALCI_S3_ENDPOINT` | string |  | **Required.** The store's S3 endpoint. Example: `https://<account>.r2.cloudflarestorage.com`. |
| `VISUALCI_S3_PUBLIC_ENDPOINT` | string |  | The endpoint browsers and the CLI upload to and download from, when it differs from the one the server uses (a store the server reaches on a cluster-internal address). Images in the web app's Content-Security-Policy come from here too. |
| `VISUALCI_S3_BUCKET` | string |  | **Required.** The bucket. |
| `VISUALCI_S3_REGION` | string | `auto` | The bucket's region. R2 takes `auto`. |
| `VISUALCI_S3_ACCESS_KEY_ID` | string |  | **Required.** Secret. The access key's ID. |
| `VISUALCI_S3_SECRET_ACCESS_KEY` | string |  | **Required.** Secret. The access key's secret. |

## Renderers

The renderers' API (`/internal/renderer`): the renderers claim PDFs to draw with a shared token, and a metrics scraper reads their numbers with a token of its own.

| Variable | Type | Default | Description |
| --- | --- | --- | --- |
| `VISUALCI_RENDERER_TOKEN` | string |  | **Required.** Secret. The token every renderer sends: the same value as the renderers' own `VISUALCI_RENDERER_TOKEN`. |
| `VISUALCI_RENDERER_VERSION` | string |  | **Required.** The renderer version documents are drawn with: part of every render's cache key, and what a renderer's claim must match exactly. The image sets it from `docker/renderer.version`; don't set it yourself. |
| `VISUALCI_METRICS_TOKEN` | string | (empty) | Secret. The token for `/internal/renderer/metrics` (Prometheus). Never give it to the renderers. Empty turns the endpoint off: no token matches it. |
| `VISUALCI_RENDERER_PORT` | integer | `0` | A port of the renderers' own (production: 5151), off by default: it serves only their routes and `/up`, and believes no `X-Forwarded-For`, so the renderers (which run untrusted PDFs) needn't reach the main port, whose trusted proxies then can be the whole pod network. Point the renderers' `VISUALCI_API_URL` at it. |

## Hosts

Routing by hostname: one server answers for the app, the API and the MCP server, and each host serves only its own paths. Set all four, each its own host, or none: a self-hosted server on one host serves everything there.

| Variable | Type | Default | Description |
| --- | --- | --- | --- |
| `VISUALCI_SITE_URL` | string |  | The marketing site's address. Signed-out visitors to the app's front page go there. Example: `https://visualci.com`. |
| `VISUALCI_APP_URL` | string |  | The web app's address, also used for the links in emails (`http://localhost` when unset). Example: `https://app.visualci.com`. |
| `VISUALCI_API_URL` | string |  | The API's address, where the CLI and CI send builds. The CLI's own `VISUALCI_API_URL` names the same address. Example: `https://api.visualci.com`. |
| `VISUALCI_MCP_URL` | string |  | The MCP server's address, where coding agents connect, and the OAuth issuer (`OAUTH_ISSUER` must match it). Example: `https://mcp.visualci.com`. |

## Network and database

Behind a load balancer: which proxies' `X-Forwarded-For` to believe, and how the database pool behaves.

| Variable | Type | Default | Description |
| --- | --- | --- | --- |
| `VISUALCI_TRUSTED_PROXIES` | comma-separated list | `10.0.0.0/8` | The proxies in front of the app whose `X-Forwarded-For` is believed, as addresses or CIDR ranges. Behind them, a request's address is the nearest one that isn't a trusted proxy. Never include addresses untrusted code can send from, such as the renderers'. |
| `VISUALCI_MCP_HOSTS` | comma-separated list | (empty) | More host names the MCP endpoint answers for, besides the configured hosts, the app's address and localhost (DNS rebinding protection). For a development server reached by another name. |
| `VISUALCI_DB_ACQUIRE_TIMEOUT` | integer | `5` | How long, in seconds, a request waits for a pooled database connection before it fails with a 503 and Retry-After, rather than hanging while the queue grows (`schedule:run` and `queue:work` wait 30). |
| `VISUALCI_DB_APPLICATION_NAME` | string |  | The `application_name` of this process's database connections, in Postgres's metrics and `pg_stat_activity`, such as `visualci-web` or `visualci-worker`. Letters, digits, dashes and underscores, at most 63 characters; anything else is ignored. |

## Sign-ups

Whether new people can sign up.

| Variable | Type | Default | Description |
| --- | --- | --- | --- |
| `VISUALCI_WAITLIST` | boolean |  | **Required in production.** `true` keeps sign-ups closed: someone new goes on the waitlist instead of getting an account. Production must set it either way, so a dropped setting never opens sign-ups by surprise; elsewhere they're open by default. |

## Development sign-in

Development and tests only.

| Variable | Type | Default | Description |
| --- | --- | --- | --- |
| `VISUALCI_DEV_LOGIN` | boolean | `false` | Lets anyone sign in as anyone by email, for local work and CI's screenshots. Only where `APP_ENV` is `local` or `testing`: anywhere else the app refuses to start with it on. |

## GitHub App

The VisualCI GitHub App: checks and comments on pull requests, its webhook, and access that follows GitHub. Sign-in with GitHub is its OAuth client, `GITHUB_CLIENT_ID` and `GITHUB_CLIENT_SECRET` (Laravel Rust, below).

| Variable | Type | Default | Description |
| --- | --- | --- | --- |
| `VISUALCI_GITHUB_APP_ID` | string |  | **Required in production.** The App's ID. |
| `VISUALCI_GITHUB_APP_PRIVATE_KEY_BASE64` | string |  | **Required in production.** Secret. The App's private key: its PEM file, base64-encoded to fit on one line. |
| `VISUALCI_GITHUB_WEBHOOK_SECRET` | string |  | **Required in production.** Secret. The App's webhook secret. Without it, the webhook (`/webhooks/github`) answers 404. |

## GitLab

GitLab, on gitlab.com or a GitLab of your own. Sign-in is its OAuth application, `GITLAB_CLIENT_ID` and `GITLAB_CLIENT_SECRET` (Laravel Rust, below). GitLab has no app installations: a project gives VisualCI access by adding its bot as a member.

| Variable | Type | Default | Description |
| --- | --- | --- | --- |
| `VISUALCI_GITLAB_URL` | string | `https://gitlab.com` | The GitLab VisualCI's OAuth application and bot are on. |
| `VISUALCI_GITLAB_BOT_TOKEN` | string |  | Secret. The bot's personal access token, with the `api` scope: access checks, commit statuses and merge request notes. |
| `VISUALCI_GITLAB_BOT_USERNAME` | string | `visualci` | The bot's username, for telling people whom to invite. |
| `VISUALCI_GITLAB_HOOK_ADDRESSES` | comma-separated list | `34.74.90.64/28,34.74.226.0/24` | The addresses gitlab.com sends webhooks from (docs.gitlab.com/user/gitlab_com/, "IP range"). On gitlab.com, a delivery from anywhere else is refused (`forge::webhook_senders`). GitLab publishes no list to read, so when `/status` names `gitlab` in `webhook_addresses_suspect`, compare this with that page and update it. |
| `VISUALCI_FORGE_PRIVATE_ADDRESSES` | boolean | `false` | Lets requests to an organization's server reach private addresses. Development only, for a local GitLab. |

## Forgejo

Forgejo (and Gitea, which shares its API): Codeberg, or a Forgejo of your own. Sign-in is its OAuth application, `FORGEJO_CLIENT_ID` and `FORGEJO_CLIENT_SECRET`, with `read:user read:repository`. Adding a repository asks once more, through a second application (`FORGEJO_HOOKS_CLIENT_ID` and `FORGEJO_HOOKS_CLIENT_SECRET`, with `write:repository`), to add its webhook: that token is used then and never stored. A repository gives VisualCI access by adding its bot as a collaborator.

| Variable | Type | Default | Description |
| --- | --- | --- | --- |
| `VISUALCI_FORGEJO_URL` | string | `https://codeberg.org` | The Forgejo VisualCI's OAuth applications and bot are on. |
| `VISUALCI_FORGEJO_BOT_TOKEN` | string |  | Secret. The bot's access token, with `write:repository`, `write:issue` and `read:user`: commit statuses, pull request comments and the hourly sync. |
| `VISUALCI_FORGEJO_BOT_USERNAME` | string | `visualci` | The bot's username, for telling people whom to add. |
| `VISUALCI_FORGEJO_SIGN_IN` | boolean | `false` | Offers signing in with Codeberg (the sign-in pages' button, and a Codeberg repository as a newcomer's first step). Off by default: VisualCI offers GitHub and GitLab, and other forges only on request. Someone who already signed in with Codeberg keeps their access, and `/auth/forgejo` still works for them. |

## Email

Email through Postmark's API. Without a token nothing is sent, and the outbox keeps the emails pending.

| Variable | Type | Default | Description |
| --- | --- | --- | --- |
| `VISUALCI_POSTMARK_SERVER_TOKEN` | string |  | **Required in production.** Secret. The Postmark server's API token. Required in production, except on a self-hosted server (`VISUALCI_SELF_HOSTED`). |
| `VISUALCI_POSTMARK_WEBHOOK_SECRET` | string |  | Secret. The password in the bounce webhook's URL (`https://postmark:<this>@<API host>/webhooks/postmark`), set as the server's bounce, spam complaint and delivery webhook. Without it, the webhook answers 404 and nothing is held. |
| `VISUALCI_MAIL_FROM` | string | `VisualCI <support@visualci.com>` | Who emails come from. |
| `VISUALCI_MAIL_REPLY_TO` | string | `support@visualci.com` | Where replies go. |

## Team

The people running this VisualCI.

| Variable | Type | Default | Description |
| --- | --- | --- | --- |
| `VISUALCI_TEAM_EMAIL` | string | `support@visualci.com` | Where new sign-ups are sent. |
| `VISUALCI_STAFF_EVENTS_PROJECT` | string |  | The project (`org/project`) whose webhook gets `feedback.received` for each feedback report sent to this server. Unset on a self-hosted server, reports wait in the database. Unset elsewhere, the webhook job's heartbeat fails once a report has waited 10 minutes. |
| `VISUALCI_ONBOARDING_WEBHOOK_URL` | string |  | Secret. Where each step of a new organization's onboarding is posted as JSON (`summary`, `subject`, `event`, `key`): sign-up, the GitHub App installed or removed, first project, token, build and review, failures, and someone who looks stuck. Unset: nothing is posted. |

## Payments

Payments through Stripe. Production refuses to start on a test key, which would take no real payments while granting real plans and credits.

| Variable | Type | Default | Description |
| --- | --- | --- | --- |
| `VISUALCI_STRIPE_SECRET_KEY` | string |  | **Required in production.** Secret. Stripe's secret or restricted key: a live one (`sk_live_`, `rk_live_`) in production. A self-hosted server (`VISUALCI_SELF_HOSTED`) needs neither this nor the webhook secret. |
| `VISUALCI_STRIPE_WEBHOOK_SECRET` | string |  | **Required in production.** Secret. The webhook's signing secret. Stripe's endpoint is `/webhooks/stripe` on the API host. |

## Self-hosting

A VisualCI you run yourself: no billing, and email only if you set it up.

| Variable | Type | Default | Description |
| --- | --- | --- | --- |
| `VISUALCI_SELF_HOSTED` | boolean | `false` | `true` on a server you run yourself: there's no billing (every organization is on the Self-hosted plan, with no credit limit), and production starts without Stripe (`VISUALCI_STRIPE_*`, then ignored) or Postmark. Without `VISUALCI_POSTMARK_SERVER_TOKEN` nothing is emailed. |

## Cloudflare

Cloudflare, for purging public gallery URLs from its cache after a change. Unset, nothing is purged.

| Variable | Type | Default | Description |
| --- | --- | --- | --- |
| `VISUALCI_CLOUDFLARE_ZONE_ID` | string | (empty) | The zone the gallery's URLs are served from. |
| `VISUALCI_CLOUDFLARE_PURGE_TOKEN` | string | (empty) | Secret. An API token that may purge that zone's cache. |

## Gallery

Public galleries.

| Variable | Type | Default | Description |
| --- | --- | --- | --- |
| `VISUALCI_GALLERY_DAILY_CREDITS` | integer | `50000` | The most gallery credits one project is charged in a day: images past it are served free. |
| `VISUALCI_GALLERY_PER_MINUTE` | integer | `120` | The most gallery and badge requests one address makes a minute, per web process: past it, a 429. Keeps the URLs from being free image hosting or a way to bill a customer for junk. |

## Live updates

The server-sent event streams the build and project pages and the CLI's `--wait` follow. The limits are each web process's own: a stream past one is refused with a 429, and the page or the CLI reads on its own instead. A stream holds no database connection while it waits.

| Variable | Type | Default | Description |
| --- | --- | --- | --- |
| `VISUALCI_LIVE_MAX_STREAMS` | integer | `2000` | The most streams one web process keeps open at once. |
| `VISUALCI_LIVE_MAX_STREAMS_PER_PRINCIPAL` | integer | `30` | The most streams one person, project token or visitor's address keeps open in one web process. |
| `VISUALCI_LIVE_MAX_STREAMS_PER_BUILD` | integer | `100` | The most streams following one build in one web process. |
| `VISUALCI_LIVE_STREAM_SECONDS` | integer | `1800` | How long one stream lasts, in seconds. It then ends, and the browser or the CLI connects again, so access is checked again. |

## Abuse limits

Limits on the work anyone on the internet can start: the GitHub App is public, so anyone can install it and send its webhook deliveries, and MCP clients register themselves with the OAuth server. Web processes share each count (the cache store). A count fills at once and empties evenly: 60 a minute is a burst of 60, then one a second.

| Variable | Type | Default | Description |
| --- | --- | --- | --- |
| `VISUALCI_GITHUB_WEBHOOKS_PER_INSTALLATION` | integer | `600` | GitHub App deliveries a minute acted on at once for one installation set up for an organization on a paid plan (or linked to a project of one). Past it a delivery is kept and acted on later at this rate (GitHub never redelivers on its own). A paid installation's deliveries count against nothing shared. |
| `VISUALCI_GITHUB_WEBHOOKS_PER_FREE_INSTALLATION` | integer | `120` | The same for an installation set up for an organization on the free plan, which anyone can make. Its deliveries also count against `VISUALCI_GITHUB_WEBHOOKS_TOTAL`. |
| `VISUALCI_GITHUB_WEBHOOKS_PER_UNCLAIMED_INSTALLATION` | integer | `60` | GitHub App deliveries a minute for one installation nobody has set up. Past it a delivery is dropped (a 202, and a warning in the log): nothing of a customer's depends on it. Its `installation` deliveries (installed, suspended, removed), which setting it up needs, count only in `VISUALCI_GITHUB_WEBHOOKS_TOTAL`. |
| `VISUALCI_GITHUB_WEBHOOKS_UNCLAIMED_TOTAL` | integer | `600` | GitHub App deliveries a minute for all the installations nobody has set up, together, so many strangers' installations can't crowd out customers' deliveries. Dropped as above past it. |
| `VISUALCI_GITHUB_WEBHOOKS_TOTAL` | integer | `6000` | GitHub App deliveries a minute for unclaimed and free installations together (paid installations' don't count). A free installation's delivery past it is kept for later; an unclaimed one's dropped. |
| `VISUALCI_GITHUB_WEBHOOKS_DEFERRED_PER_INSTALLATION_MB` | integer | `50` | The most megabytes of deliveries kept for later for one paid installation. Past a cap, a delivery is answered 503 (GitHub logs it as failed, and the redelivery check sends it again later) with an error in the log. |
| `VISUALCI_GITHUB_WEBHOOKS_DEFERRED_PER_FREE_INSTALLATION_MB` | integer | `5` | The most megabytes kept for later for one free installation. |
| `VISUALCI_GITHUB_WEBHOOKS_DEFERRED_FREE_TOTAL_MB` | integer | `50` | The most megabytes kept for later for every free installation together, so free installations, which anyone can make, can't fill the store paid ones need. |
| `VISUALCI_GITHUB_WEBHOOKS_DEFERRED_TOTAL_MB` | integer | `500` | The most megabytes kept for later for every installation together. |
| `VISUALCI_OAUTH_REGISTRATIONS_PER_REDIRECT_HOST` | integer | `50` | OAuth client registrations (`/oauth/register`) a day from one address (an IPv6 address's /64, since one host gets a whole /64) for one redirect URI host. Hosted platforms (such as claude.ai's connectors) register their users' clients from shared addresses with their own callback host, so each gets a count of its own. |
| `VISUALCI_OAUTH_REGISTRATIONS_PER_ADDRESS` | integer | `60` | OAuth client registrations a day from one address (or IPv6 /64) across every redirect host that isn't a known platform's, and three times that from an IPv6 /48. |
| `VISUALCI_OAUTH_REDIRECT_HOSTS_PER_ADDRESS` | integer | `3` | How many different redirect hosts (other than known platforms') one address registers clients for in a day. |
| `VISUALCI_OAUTH_PLATFORM_REDIRECT_HOSTS` | comma-separated list | `claude.ai,claude.com,chatgpt.com` | Known platforms' callback hosts (a host or any subdomain of it): their users' MCP clients register from the platform's shared addresses, so each gets `VISUALCI_OAUTH_REGISTRATIONS_PER_PLATFORM_HOST` a day per address, outside the per-address limit. |
| `VISUALCI_OAUTH_REGISTRATIONS_PER_PLATFORM_HOST` | integer | `2000` | OAuth client registrations a day for one known platform's callback host from one address in the platform's published egress ranges. |
| `VISUALCI_OAUTH_PLATFORM_ADDRESSES` | string | (empty) | Replaces known platforms' egress ranges: `host=cidr,cidr;host=cidr`. Unset, claude.ai and claude.com use Anthropic's published outbound ranges and chatgpt.com OpenAI's published list, read daily. |
| `VISUALCI_OAUTH_PLATFORM_UNVERIFIED_PER_DAY` | integer | `2000` | OAuth client registrations a day for one known platform's callback host from every address outside its egress ranges together: a shared pool, so naming a platform's host from elsewhere can use up only this. |
| `VISUALCI_OAUTH_PLATFORM_UNVERIFIED_PER_ADDRESS` | integer | `500` | Of that pool, how many one address may use in a day. |
| `VISUALCI_OAUTH_UNUSED_CLIENTS` | integer | `100000` | The most registered OAuth clients that have never connected. A registration past it first deletes the oldest of them registered over a day ago with no sign-in under way (a warning in the log), and is refused with a 429 while none is that old; `oauth:prune` deletes the rest after a week. |
| `VISUALCI_OAUTH_UNUSED_CLIENTS_CEILING` | integer | `150000` | Past this many clients that have never connected, the oldest are deleted whatever their age, so young registrations can't keep new ones out. |

## Fork pull request builds

Limits on fork pull request builds (`POST /api/v1/builds/fork`), counted an hour at a time in the cache store.

| Variable | Type | Default | Description |
| --- | --- | --- | --- |
| `VISUALCI_FORK_BUILDS_PER_ADDRESS` | integer | `60` | Fork pull request builds asked for from one address in an hour, before GitHub is asked about them. |
| `VISUALCI_FORK_BUILD_CHECKS_PER_REPOSITORY` | integer | `200` | First claims (before any proof) checked with GitHub for one repository in an hour, counted before GitHub is asked: each check costs the repository's installation three API calls. |
| `VISUALCI_FORK_BUILD_CHECKS_PER_INSTALLATION` | integer | `1000` | First claims checked with GitHub for one installation of the App in an hour, all its repositories together: this caps them well under the installation's 5,000 API calls an hour, which its checks and comments share. |
| `VISUALCI_FORK_BUILDS_PER_PULL_REQUEST` | integer | `60` | Fork pull request builds made for one pull request in an hour (every shard's request counts). |
| `VISUALCI_FORK_BUILDS_PER_PULL_REQUEST_MONTH` | integer | `300` | Fork pull request builds made for one pull request in 30 days. |
| `VISUALCI_FORK_BUILD_REFUSALS_PER_ADDRESS` | integer | `20` | Claims GitHub refused from one address (an IPv6 address's /48) in an hour, before its claims stop being checked. |
| `VISUALCI_FORK_BUILDS_PER_ORGANIZATION_MONTH` | integer | `1000` | Fork pull request builds one organization's projects make in 30 days. One fork (a head repository) makes at most a fifth of them. |
| `VISUALCI_FORK_BUILDS_PER_AUTHOR_MONTH` | integer | `100` | Fork pull request builds one pull request author's pull requests make in an organization's projects in 30 days. |
| `VISUALCI_FORK_BUILD_SNAPSHOTS` | integer | `2000` | The most snapshots one fork pull request build takes. |

## GitHub Actions builds without a token (OIDC)

Builds from GitHub Actions' OIDC ID tokens (`POST /api/v1/builds/oidc`).

| Variable | Type | Default | Description |
| --- | --- | --- | --- |
| `VISUALCI_GITHUB_OIDC_AUDIENCE` | string | `https://api.visualci.com` | The audience an ID token must name: the API's URL, which the CLI asks GitHub for. A self-hosted install sets it to its own API URL (the `VISUALCI_API_URL` its CLIs use, with no trailing slash). |
| `VISUALCI_GITHUB_OIDC_JWKS_URL` | string | `https://token.actions.githubusercontent.com/.well-known/jwks` | Where GitHub publishes the keys its ID tokens are signed with. |
| `VISUALCI_GITHUB_OIDC_EXCHANGES_PER_REPOSITORY` | integer | `2000` | ID tokens exchanged for one repository in an hour (every job of every run counts). |
| `VISUALCI_GITHUB_OIDC_BUILDS_PER_RUN` | integer | `20` | Builds one run attempt makes (one per suite name; the run's jobs with the same name share one). |

## cigen's pass-record store

The store's limits, for each repository owner.

| Variable | Type | Default | Description |
| --- | --- | --- | --- |
| `VISUALCI_CIGEN_PASSES_PER_OWNER` | integer | `50000` | The most passes one owner (a GitHub user or organization) holds. A record past it isn't kept. |
| `VISUALCI_CIGEN_RECORDS_PER_OWNER_HOUR` | integer | `5000` | Records one owner's runs may send in an hour. A record past it isn't kept. |
| `VISUALCI_CIGEN_LOOKUPS_PER_OWNER_MINUTE` | integer | `600` | Lookups one owner's runs may send in a minute (a run's planner sends one). Past it a lookup is answered 429, and cigen runs every job. |
| `VISUALCI_CIGEN_TOKENLESS_LOOKUPS_PER_REPOSITORY_MINUTE` | integer | `300` | Lookups without a token (a fork's pull request) for one repository in a minute, from anyone. They have counts of their own, so nobody can spend an owner's on its runs. |
| `VISUALCI_CIGEN_TOKENLESS_LOOKUPS_PER_ADDRESS_MINUTE` | integer | `60` | Lookups without a token from one address (an IPv4 address, or an IPv6 /48) in a minute. |

## Logs

Where production's logs are read from.

| Variable | Type | Default | Description |
| --- | --- | --- | --- |
| `VISUALCI_LOKI_URL` | string |  | The Loki query API the admin `logs` tool reads (its base URL, before `/loki/api/v1`): a proxy that answers only from VisualCI's tenant. Unset, the tool answers that logs aren't connected. |

## cigen's pass-record store: GitHub

The installation that reads public repositories whose owners haven't installed the App.

| Variable | Type | Default | Description |
| --- | --- | --- | --- |
| `VISUALCI_CIGEN_INSTALLATION` | string | (empty) | The id of one of the App's installations (VisualCI's own organization's), used to read a public repository's default branch and visibility when its owner hasn't installed the App. Empty: such repositories get no trusted scope. |

## Heartbeats

Each scheduled job pushes its result to a [Gatus](https://gatus.io) external endpoint, so a run that failed, or no run at all, alerts. Each pair is the endpoint's URL and its token; a job without a URL pushes nothing.

| Variable | Type | Default | Description |
| --- | --- | --- | --- |
| `VISUALCI_EMAILS_HEARTBEAT_URL` | string |  | Email delivery (the worker, every five minutes). |
| `VISUALCI_EMAILS_HEARTBEAT_TOKEN` | string |  | Secret. Email delivery's token. |
| `VISUALCI_SIGNUPS_HEARTBEAT_URL` | string |  | Sign-up notices to the team. |
| `VISUALCI_SIGNUPS_HEARTBEAT_TOKEN` | string |  | Secret. Sign-up notices' token. |
| `VISUALCI_LIVE_HEARTBEAT_URL` | string |  | The live-update check (every minute): a notification reaches each process's listener. |
| `VISUALCI_LIVE_HEARTBEAT_TOKEN` | string |  | Secret. The live-update check's token. |
| `VISUALCI_DEVICE_PRUNE_HEARTBEAT_URL` | string |  | Pruning expired device sign-ins. |
| `VISUALCI_DEVICE_PRUNE_HEARTBEAT_TOKEN` | string |  | Secret. Device sign-in pruning's token. |
| `VISUALCI_FORGE_SYNC_HEARTBEAT_URL` | string |  | Syncing access from GitHub (the hourly recheck). |
| `VISUALCI_FORGE_SYNC_HEARTBEAT_TOKEN` | string |  | Secret. Forge access sync's token. |
| `VISUALCI_RETENTION_HEARTBEAT_URL` | string |  | Image retention (daily). |
| `VISUALCI_RETENTION_HEARTBEAT_TOKEN` | string |  | Secret. Image retention's token. |
| `VISUALCI_DEMO_HEARTBEAT_URL` | string |  | The demo organization's daily reset. |
| `VISUALCI_DEMO_HEARTBEAT_TOKEN` | string |  | Secret. The demo reset's token. |
| `VISUALCI_BUILDS_EXPIRE_HEARTBEAT_URL` | string |  | The builds sweep (every minute). |
| `VISUALCI_BUILDS_EXPIRE_HEARTBEAT_TOKEN` | string |  | Secret. The builds sweep's token. |
| `VISUALCI_GROUPS_CHECK_HEARTBEAT_URL` | string |  | The daily check of snapshot groups. |
| `VISUALCI_GROUPS_CHECK_HEARTBEAT_TOKEN` | string |  | Secret. The groups check's token. |
| `VISUALCI_CREDIT_OVERRIDES_HEARTBEAT_URL` | string |  | The daily reminder to organizations whose credit override ends within a week. |
| `VISUALCI_CREDIT_OVERRIDES_HEARTBEAT_TOKEN` | string |  | Secret. The credit override reminder's token. |
| `VISUALCI_WEBHOOK_REDELIVERY_HEARTBEAT_URL` | string |  | The check for GitHub App deliveries that failed (every ten minutes), which asks GitHub to redeliver them. |
| `VISUALCI_WEBHOOK_REDELIVERY_HEARTBEAT_TOKEN` | string |  | Secret. The redelivery check's token. |
| `VISUALCI_PLATFORM_ADDRESSES_HEARTBEAT_URL` | string |  | Reading known platforms' published egress ranges (hourly; healthy while the copy kept is under two days old). |
| `VISUALCI_PLATFORM_ADDRESSES_HEARTBEAT_TOKEN` | string |  | Secret. The platform ranges check's token. |
| `VISUALCI_ONBOARDING_HEARTBEAT_URL` | string |  | Onboarding events to the team's webhook (every minute; fails when one waited over 10 minutes to be posted). |
| `VISUALCI_ONBOARDING_HEARTBEAT_TOKEN` | string |  | Secret. The onboarding events' token. |
| `VISUALCI_BLOB_PREVIEWS_HEARTBEAT_URL` | string |  | Image previews (every minute; fails after three failed runs, or over an hour behind the images stored). |
| `VISUALCI_BLOB_PREVIEWS_HEARTBEAT_TOKEN` | string |  | Secret. The image previews' token. |
| `VISUALCI_PROJECT_WEBHOOKS_HEARTBEAT_URL` | string |  | Projects' webhook deliveries (every minute; fails when a delivery has been due for half an hour without an attempt, never because a team's endpoint is down). |
| `VISUALCI_PROJECT_WEBHOOKS_HEARTBEAT_TOKEN` | string |  | Secret. The webhook deliveries' token. |
| `VISUALCI_GITLAB_SYNC_HEARTBEAT_URL` | string |  | The hourly GitLab sync (fails on a database error, a GitLab refusal, two GitLab failures in a row, or no bot). |
| `VISUALCI_GITLAB_SYNC_HEARTBEAT_TOKEN` | string |  | Secret. The GitLab sync's token. |
| `VISUALCI_GITLAB_INSTANCES_SYNC_HEARTBEAT_URL` | string |  | The hourly sync of organizations' own GitLabs, with the warnings before a project's token expires (fails on the database or the email queue, never because an organization's GitLab didn't answer). |
| `VISUALCI_GITLAB_INSTANCES_SYNC_HEARTBEAT_TOKEN` | string |  | Secret. Its token. |
| `VISUALCI_FORGEJO_SYNC_HEARTBEAT_URL` | string |  | The hourly Forgejo sync (fails when Codeberg or the database can't answer, or the bot isn't configured). |
| `VISUALCI_FORGEJO_SYNC_HEARTBEAT_TOKEN` | string |  | Secret. Its token. |

## Build processing

Processing builds (the worker), and the comparisons the web app computes in requests (a local run's early comparisons, the previous-build view).

| Variable | Type | Default | Description |
| --- | --- | --- | --- |
| `VISUALCI_FINGERPRINT_CONCURRENCY` | integer | `8` | How many new image files one build's processing downloads and fingerprints at once. Each is decoded on a thread of its own, off the threads that serve requests and keep locks alive. |
| `VISUALCI_COMPARE_CONCURRENCY` | integer | `2` | How many comparisons one web process computes at once for early comparisons and the previous-build view, whatever builds they're for (MCP's `get_snapshot` has its own slots, so a pod's peak is this plus those): early comparisons (`POST /api/v1/builds/{pid}/compare`, a local run checking each test) and the web app's "Compared with: previous build" view. Each downloads and diffs files in the request. An early comparison that finds no free slot within 8 seconds is answered 429 with `Retry-After: 10`, and the CLI asks again; the view waits 10 seconds, then the page asks again. |
| `VISUALCI_FINISH_RUNS_WITHIN_SECONDS` | integer | `0` | How long a worker's build run goes on after `SIGTERM` (a rollout) before it stops between snapshots and queues its build again (`domain::shutdown`); 0 stops at once. The worker pods' `terminationGracePeriodSeconds` must be longer, by one snapshot's comparison and the queueing. |

## Review reminders

The setting for these reminders: when they start.

| Variable | Type | Default | Description |
| --- | --- | --- | --- |
| `VISUALCI_REVIEW_REMINDERS_SINCE` | RFC 3339 time |  | Builds that finished before this time (RFC 3339) never get a reminder. Unset, it's when reminders arrived on this server's database (an upgrade's migration), and never before their launch, 2026-12-11T03:10:00Z, so the builds already waiting then aren't all reminded at once. Example: `2026-12-11T03:10:00Z`. |

## Laravel Rust

The framework reads these itself, under its own names.

| Variable | Type | Default | Description |
| --- | --- | --- | --- |
| `APP_ENV` | string | `production` | `production`, `local` or `testing`. The image sets `production`. |
| `APP_KEY` | string |  | **Required in production.** Secret. Laravel's encryption key for sessions and cookies: 32 random characters. A new key signs everyone out. |
| `APP_URL` | string |  | The server's address, for URLs the framework builds. On one host, the only address you set. Example: `https://visualci.example.com`. |
| `APP_BASE_PATH` | string |  | Where the app's files are (`public/`, `storage/`). The image sets `/app`. |
| `SERVER_HOST` | string |  | The address the web server listens on. The image sets `0.0.0.0`. |
| `SERVER_PORT` | integer |  | The web server's port. The image sets `5150`. |
| `LOG_CHANNEL` | string |  | Where logs go. The image sets `stderr`. |
| `DATABASE_URL` | string |  | Secret. The Postgres URL, with its credentials. Example: `postgres://visualci:secret@db:5432/visualci`. |
| `DB_CONNECTION` | string | `pgsql` | `pgsql`. |
| `DB_MAX_CONNECTIONS` | integer | `10` | The most database connections each process holds. Keep the sum across processes within Postgres's limit. Each minute's `schedule:run` raises it to 6 when lower: its dispatches run one after another, beside the builds sweep and one daily task. It and `queue:work` wait up to 30 seconds for a connection, not VISUALCI_DB_ACQUIRE_TIMEOUT's 5. |
| `CACHE_STORE` | string |  | `database`: the cache in Postgres, shared by every process. |
| `SESSION_DRIVER` | string |  | `database`: sign-in sessions in Postgres, shared by every process. |
| `QUEUE_CONNECTION` | string |  | `database`: the job queue in Postgres, worked by `queue:work`. |
| `GITHUB_CLIENT_ID` | string |  | **Required in production.** The GitHub App's OAuth client ID, for signing in with GitHub. |
| `GITHUB_CLIENT_SECRET` | string |  | **Required in production.** Secret. The GitHub App's OAuth client secret. |
| `GITLAB_CLIENT_ID` | string |  | The GitLab OAuth application's ID, for signing in with GitLab. |
| `GITLAB_CLIENT_SECRET` | string |  | Secret. The GitLab OAuth application's secret. |
| `FORGEJO_CLIENT_ID` | string |  | The Forgejo OAuth application's client ID, for signing in with Codeberg (scopes `read:user read:repository`). |
| `FORGEJO_CLIENT_SECRET` | string |  | Secret. The Forgejo OAuth application's client secret. |
| `FORGEJO_HOOKS_CLIENT_ID` | string |  | A second Forgejo OAuth application (`write:repository`), for adding a repository's webhook with its admin's one-time permission. |
| `FORGEJO_HOOKS_CLIENT_SECRET` | string |  | Secret. Its client secret. |

## OAuth for MCP clients

The OAuth server MCP clients sign in through (oauth-provider-laravel) reads these.

| Variable | Type | Default | Description |
| --- | --- | --- | --- |
| `OAUTH_ISSUER` | string |  | The OAuth issuer: `VISUALCI_MCP_URL`. With the four hosts set, production refuses to start when it differs. Example: `https://mcp.visualci.com`. |
| `OAUTH_AUTHORIZATION_ENDPOINT` | string |  | The consent page: `/oauth/authorize` on `VISUALCI_APP_URL`, checked like `OAUTH_ISSUER`. Example: `https://app.visualci.com/oauth/authorize`. |

## Development and tests

Never set these in production.

| Variable | Type | Default | Description |
| --- | --- | --- | --- |
| `VISUALCI_NOW` | string |  | Stands in for the clock in credit allowances (RFC 3339), for screenshots of seeded data. |
| `VISUALCI_APP_TEST_DATABASE_URL` | string |  | The tests' Postgres (each test borrows a copy of it). Default: CI's, `postgres://visualci:visualci@127.0.0.1:55433/visualci_app_test`. |
| `VISUALCI_APP_TEST_S3_ENDPOINT` | string |  | The tests' blob store (RustFS or MinIO). Default: CI's, `http://127.0.0.1:59000`. |
| `VISUALCI_EMAIL_SNAPSHOTS` | string |  | A folder the email tests write each email's HTML to, for review. |
| `VISUALCI_GOLDEN_UPDATE` | string |  | `1` makes the tests write their golden files (this page among them) instead of comparing. |
