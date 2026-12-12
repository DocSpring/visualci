---
title: Self-hosting
description: Run VisualCI on your own machines. The server, CLI and renderers are open source under Apache-2.0; you need Postgres, an S3-compatible bucket and a machine for the renderers.
---

VisualCI is open source under Apache-2.0, in one repository: [github.com/DocSpring/visualci](https://github.com/DocSpring/visualci). The server, the CLI, the fingerprint library and the renderers are all there, and self-hosting is free.

## What it needs

- **Postgres** for builds, snapshots, baselines and the job queue.
- **An S3-compatible bucket** for uploaded files, rendered pages and diff images: S3, R2, MinIO and RustFS all work.
- **The server**, `docker/app.Dockerfile`. One image runs the web server (the API, the MCP server and the web app), the queue worker that compares snapshots, the scheduler and the migrations.
- **A machine for the renderers**, `docker/renderer.Dockerfile`. They draw PDFs into page images. They handle untrusted files, so run them on a machine of their own, sandboxed (we use gVisor), with no network access beyond the server.

## The server

The server is written in [Laravel Rust](https://laravel.com/rust), so its commands are Laravel's. Run the image four ways, with the same environment:

| Command | What it does |
| --- | --- |
| `serve` | The web server, on port 5150. Health check: `GET /up`. |
| `queue:work --queue=sign-in,default,bundles` | The worker: comparisons, checks and emails, listing each GitHub sign-in's repositories first, and unpacking the bundles clients upload. Run one more with `--queue=sign-in` alone, so a long comparison never makes someone signing in wait, and one with `--queue=bundles` alone if you serve many bundle uploads, so a few minutes' unpacking never holds up comparisons. |
| `schedule:work` | The scheduler: the build sweep every five minutes, and image retention daily. |
| `migrate --force` | The migrations. Run it before each new version starts. |

Set these environment variables. [Environment variables](/docs/self-hosting/environment-variables/) lists every one the server reads, with its type and default.

| Variable | What it is |
| --- | --- |
| `DATABASE_URL` | The Postgres URL. Set `DB_CONNECTION=pgsql`, and `CACHE_STORE`, `SESSION_DRIVER` and `QUEUE_CONNECTION` to `database`. |
| `APP_KEY` | A random secret of 32 characters. It signs sign-in sessions. |
| `VISUALCI_S3_ENDPOINT`, `VISUALCI_S3_BUCKET`, `VISUALCI_S3_ACCESS_KEY_ID`, `VISUALCI_S3_SECRET_ACCESS_KEY` | The bucket. |
| `VISUALCI_RENDERER_TOKEN` | A secret the renderers send with every request. |
| `APP_URL` | The server's address, such as `https://visualci.example.com`. On one host, leave `VISUALCI_APP_URL`, `VISUALCI_API_URL`, `VISUALCI_MCP_URL` and `VISUALCI_SITE_URL` unset, or set all four to hosts of their own. |
| `GITHUB_CLIENT_ID`, `GITHUB_CLIENT_SECRET`, `VISUALCI_GITHUB_APP_ID`, `VISUALCI_GITHUB_APP_PRIVATE_KEY_BASE64`, `VISUALCI_GITHUB_WEBHOOK_SECRET` | A GitHub App of your own: sign-in, and checks on pull requests. |
| `VISUALCI_WAITLIST` | `false` to let people sign up, `true` to put them on a waitlist. |
| `VISUALCI_SELF_HOSTED` | `true`. There's no billing: every organization is on the Self-hosted plan, with no credit limit. |

The image sets `VISUALCI_RENDERER_VERSION` (`docker/renderer.version`), which is part of every render cache key.

With `VISUALCI_SELF_HOSTED=true` the server needs no payments (Stripe) or email (Postmark). Set `VISUALCI_POSTMARK_SERVER_TOKEN` if you want emails, such as invitations and a forge token about to expire: without it nothing is emailed. With `APP_ENV=production`, which the image sets, the server refuses to start when anything in the table is missing, and lists everything that is.

## The renderers

Each renderer asks the server for work, draws the PDF and uploads the pages:

| Variable | What it is |
| --- | --- |
| `VISUALCI_API_URL` | The server's address. |
| `VISUALCI_RENDERER_TOKEN` | The same value as the server's. |
| `VISUALCI_RENDERER_VERSION` | Set by the image. |

Run as many as you need: they share the queue.

## Pointing the CLI at it

Set `VISUALCI_API_URL` to your server's address wherever the CLI runs, and use project tokens from your server. Everything else in these docs works the same.
