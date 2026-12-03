---
title: Security
description: How VisualCI protects your snapshots, your account and your CI tokens.
---

_Last updated: 1 December 2026_

This page describes what we do today. We don't have a SOC 2 report yet.

## Encryption

- **In transit.** Every connection to VisualCI uses HTTPS: the website, the web app, the API, the MCP server, and
  the uploads and downloads between your CI and our file storage.
- **At rest.** Your images and PDFs are stored in Cloudflare R2, which encrypts everything at rest. Database
  backups are stored the same way, in a separate bucket. Secrets in our Kubernetes cluster are encrypted at rest.

## Isolation between customers

- Every API, web and MCP request checks that you belong to the organization that owns the project. A public
  project, like the [demo](https://app.visualci.com/visualci/demo), can be read by anyone but changed only by its
  members.
- Files are never served from a public address. After that check, the app hands out a signed link that expires
  after an hour. Links in pull request comments last a week, so the images still show while the PR is open.
- Files go straight between your CI and storage through those signed links. They don't pass through our app
  servers.

## PDF rendering

PDFs are the riskiest thing we handle, so they're rendered away from everything else:

- Renderers run on their own server, used for nothing else.
- Each one runs in a gVisor sandbox, with no access to the database and no Kubernetes credentials.
- They can reach only VisualCI's API, to claim work, and file storage, through signed links. They can't reach
  anything else on the internet.

## Accounts and tokens

- You sign in with GitHub. We never see your GitHub password, and we don't keep a GitHub access token for your
  account.
- API and CI tokens are shown once and stored only as hashes, so a copy of our database doesn't reveal them.
- Roles (Admin, Member and Read) decide who can approve changes and change settings.
- Card details go to Stripe. We never see your card number.

## Backups and retention

- The database is backed up continuously, with a full backup every day, kept for 30 days. The continuous
  backup files are locked for 14 days, so even our own backup credentials can't delete or overwrite them.
- Images and PDFs are deleted 90 days after the last build that used them, except the ones your current baselines
  use.
- The [privacy policy](/privacy/) lists what we keep and for how long.

## AI and your data

VisualCI doesn't run AI models. Your snapshots are compared by our own code. We don't use them, or anything else
you send us, to train models, and we don't send them to anyone who would. Your own AI agents see what you let
them see through the MCP server.

## Providers

The [subprocessors page](/subprocessors/) lists every company that handles your data for us.

## Reporting a vulnerability

Email [support@visualci.com](mailto:support@visualci.com) with "Security" in the subject. Please give us a
reasonable time to fix the problem before you publish it, and don't access other customers' data or disrupt the
service while you test.
