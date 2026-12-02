---
title: Self-hosting
description: Run VisualCI on your own machines. The server, CLI and renderers are open source under Apache-2.0; you need Postgres, an S3-compatible bucket and a machine for the renderers.
---

VisualCI is open source under Apache-2.0, in one repository: [github.com/DocSpring/visualci](https://github.com/DocSpring/visualci). The server, the CLI, the fingerprint library and the renderers are all there, and self-hosting is free.

## What it needs

- **Postgres** for builds, snapshots, baselines and the job queue.
- **An S3-compatible bucket** for uploaded files, rendered pages and diff images: S3, R2, MinIO and RustFS all work.
- **The server**, `docker/server.Dockerfile`. It serves the API, the MCP server and the web app, and runs the comparison workers.
- **A machine for the renderers**, `docker/renderer.Dockerfile`. They draw PDFs into page images. They handle untrusted files, so run them on a machine of their own, sandboxed (we use gVisor), with no network access beyond the server.

## The server

The server is written in [Laravel Rust](https://laravel.com/rust), in the repository's `app/` folder. Its binary is `visualci-app`: with no arguments it serves, and `visualci-app migrate` runs the database migrations, so run that before starting a new version. `visualci-app key:generate` makes an `APP_KEY`.

Set these environment variables:

| Variable | What it is |
| --- | --- |
| `DB_CONNECTION`, `DATABASE_URL` | `pgsql`, and the Postgres URL. |
| `S3_ENDPOINT`, `S3_BUCKET`, `S3_ACCESS_KEY_ID`, `S3_SECRET_ACCESS_KEY` | The bucket. The server doesn't start without them. |
| `S3_REGION` | Optional: the bucket's region. Defaults to `auto`. |
| `S3_PUBLIC_ENDPOINT` | Optional: the endpoint the CLI uploads to, when it differs from the one the server uses (a store inside your cluster). |
| `APP_KEY` | The server's secret key, for encryption and signing. |
| `RENDERER_TOKEN` | A secret the renderers send with every request. |
| `RENDERER_VERSION` | The renderer image's version (`docker/renderer.version`). It's part of every render cache key. |
| `APP_URL` | The server's address, such as `https://visualci.example.com`. |

### One host or four

The simple setup is one host: set `APP_URL` and none of the four host URLs below, and that address serves the web app, the API and the MCP server.

visualci.com runs on four hosts instead: the site, the web app, the API and the MCP server each have their own. For that, set all four, each with `https://` and a different host name. In production the server won't start with only some of them set.

| Variable | What it is |
| --- | --- |
| `VISUALCI_SITE_URL`, `VISUALCI_APP_URL`, `VISUALCI_API_URL`, `VISUALCI_MCP_URL` | The addresses of the site, the web app, the API and the MCP server. |
| `OAUTH_ISSUER`, `OAUTH_AUTHORIZATION_ENDPOINT` | Sign-in for MCP clients: `OAUTH_ISSUER` is `VISUALCI_MCP_URL`, and the authorization endpoint is `<VISUALCI_APP_URL>/oauth/authorize`. In production the server won't start when they don't match. |
| `GITHUB_CLIENT_ID`, `GITHUB_CLIENT_SECRET` | Sign-in with GitHub. |
| `GITHUB_APP_ID` | Optional: a GitHub App of your own, for checks on pull requests. |

## The renderers

Each renderer asks the server for work, draws the PDF and uploads the pages:

| Variable | What it is |
| --- | --- |
| `VISUALCI_API_URL` | The server's address. |
| `VISUALCI_RENDERER_TOKEN` | The server's `RENDERER_TOKEN`. |
| `VISUALCI_RENDERER_VERSION` | Set by the image. |

Run as many as you need: they share the queue.

## Pointing the CLI at it

Set `VISUALCI_API_URL` to your server's address wherever the CLI runs, and use project tokens from your server. Everything else in these docs works the same.
