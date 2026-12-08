---
title: Privacy policy
description: What VisualCI stores, why, who processes it, how long it's kept, and how to reach us.
---

_Last updated: 7 December 2026_

## Who we are

VisualCI is a product of DocSpring, Inc., a Delaware corporation. Our mailing address is 9450 SW Gemini Dr,
PMB 95273, Beaverton, OR 97008-7105, United States. For privacy questions or requests, email
[support@visualci.com](mailto:support@visualci.com) with "Privacy" in the subject.

Our EU representative under Article 27 of the GDPR is Rickert Rechtsanwaltsgesellschaft mbH, Colmantstraße 15,
53115 Bonn, Germany ([art-27-rep-docspring@rickert.law](mailto:art-27-rep-docspring@rickert.law)).

## Our role

We are the controller for the information we use to run your account, organizations, billing and support.

The files your tests send us (PDFs, screenshots, images, and JSON, HTML or text snapshots) are your content. We
process them on your instructions, to compare them and show you the results. If a file contains personal information
about someone else, you decide what goes into it. Please send test data, not real people's documents.

## What we collect

- **Your account.** When you sign in with GitHub, GitHub sends us your GitHub user ID, username, name, email address
  and avatar URL. We don't get your GitHub password, and we don't store a GitHub access token for your account.
- **Organizations and projects.** Their names, their members and roles, project settings, ignore rules and the
  repository a project is linked to.
- **Tokens.** For each personal access token and project token: its name, the first characters, a hash of the rest,
  and when it was last used. We can't read a token after it's created.
- **Builds.** For each build: the commit, branch, pull request number and parent commits, the CI provider's
  environment details the CLI sends, the build's settings (`visualci.yml`), and its results. For a local build run on
  your own machine, the CLI also sends your local user name, your machine's name and whether the working tree had
  uncommitted changes.
- **Snapshots.** The files you upload, the page images we render from PDFs, the text we extract from each page, and
  the diffs, changed regions and fingerprints we compute from them.
- **Reviews.** Each approval or rejection: which snapshots, when, and which user made it. A review made with a project
  token is recorded without a user.
- **Feedback from agents.** What a coding agent sends with `support_send` or the feedback API: the title, kind and
  description, and the optional fields it fills in (such as the task, the tool and the error).
- **Billing.** Your plan, credit balance, credit usage, credit pack purchases, and your Stripe customer and
  subscription IDs. Stripe handles card entry and payment; we never see your card number.
- **Support email.** Messages you send to support@visualci.com and anything you attach.
- **Analytics.** Pages viewed on visualci.com and app.visualci.com, with the referring site, browser, operating
  system, screen size and country, counted by Plausible. Plausible sets no cookies and stores no IP addresses: it
  tells visits apart by a hash of the IP address and browser that changes every day.
- **Error reports.** When our servers or the web app in your browser hit an error, Sentry records it: the error,
  where in our code it happened, the page or request (with the organization or project it names), and the browser
  and operating system. They carry no IP address, cookies, request bodies or what you typed.
- **Logs.** Requests to our servers, with IP addresses, times, paths and errors, to run and secure the service.

## How we use it

- To provide VisualCI: sign you in, store and compare your snapshots, report GitHub checks, record reviews, count
  credits and bill for paid plans.
- To keep it secure and working: prevent abuse, investigate problems and fix bugs.
- To answer support requests and read agents' feedback, which shapes what we build next.
- To see which pages people visit and where they come from, in aggregate (analytics).
- To meet legal obligations, such as tax and accounting records.

We don't sell personal information, and we don't use your snapshots for anything except providing the service to
you.

VisualCI runs no AI models. It never sends your content to an AI provider, and we don't use your content to train
AI models. When a coding agent reviews your changes, that's your own agent, run by the AI provider you chose (see
below).

Where the GDPR applies, our legal bases are: performing our contract with you (your account, the service and
billing); our legitimate interests in running a secure, reliable service and answering questions; and our legal
obligations.

## Coding agents and MCP

VisualCI is built to be used by coding agents. When you give an agent a personal access token or a project token,
it can do anything that token allows: read builds and snapshots, approve or reject changes, and manage projects and
tokens. We treat its actions as yours. Every review is recorded on the build. Delete a token on your account page or
a project's Tokens tab to stop an agent using it.

What an agent reads through our MCP server or API goes to that agent and to whichever AI provider runs it. That
provider's own terms and privacy policy apply to what it receives.

## GitHub

The VisualCI GitHub App, when you install it on a repository, can read the repository's metadata (including who can
reach it and with which permission), its pull requests, its GitHub Actions runs and its files, read the members of the
organization that installed it, read the email addresses of the users who sign in, write check runs, and write one
comment on each pull request. It opens the repository's files only to find its licence, so an open-source project
gets its free credits: the licence files and package manifests (such as package.json or Cargo.toml) at its root, and,
when a licence file points to licence texts elsewhere in the repository, its list of file names and those texts. It reads Actions runs only to notice a run that ended before it finished
sending a build. We use it to post a check on each commit, keep VisualCI's comment on each pull request up to
date, link builds to pull requests, and give the people who can reach a linked repository on GitHub the matching
access to its VisualCI organization. You can uninstall it in your GitHub settings at any time.

## Service providers

The [subprocessors page](/subprocessors/) lists the companies that process data for us, what each one does and
where. Each provider gets only what its job needs. Our team works from New Zealand through DocSpring NZ Limited, which
provides development, operations and support; authorized staff can access your data to run the service and answer
your requests.

We may also share information with professional advisers when necessary, with authorities when the law requires it,
or as part of a sale or merger of the business, with the same protections.

If we add a provider that would receive your content, we'll update that list first.

## International transfers

DocSpring, Inc. is a United States company. Your snapshots and our database are stored in the European Union
(Germany and Finland, with files in Cloudflare's Western Europe region), but some providers, our team in New Zealand
and our US company can process information elsewhere. New Zealand has an EU adequacy decision. For other transfers
covered by the GDPR, we rely on appropriate safeguards such as the European Commission's Standard Contractual Clauses.
Email us for details.

## How long we keep it

- **Images and PDFs** are deleted 90 days after the last build that used them, except the ones your current
  baselines use.
- **Builds, their results and reviews** are kept until you ask us to delete them, or your organization is deleted.
- **Your account** is kept until you ask us to delete it.
- **Deleting an account or organization:** email support@visualci.com. We confirm the request and delete the data
  within 30 days. Billing records stay in Stripe for as long as accounting law requires.
- **Backups** of our database are kept for 30 days, so deleted data can remain in a backup for up to 30 days.
- **Server logs** are kept for 14 days.
- **Agent feedback and support email** are kept as business records until you ask us to delete them.

## Cookies

The web app uses one cookie to keep you signed in, and a short-lived one during GitHub sign-in to protect it. Your
browser remembers your light or dark theme in local storage. We don't use analytics, advertising or tracking cookies.
Our page analytics (Plausible) work without cookies.

## Your rights

Where the GDPR or similar laws apply, you can ask for access to your information, a copy of it, correction, deletion,
or restriction of processing, and you can object to processing based on our legitimate interests. Email
support@visualci.com or our EU representative. We may ask you to confirm who you are. We answer within one month.
You can also complain to a data protection authority, for example in the EU country where you live or work.

## Security

All connections use HTTPS. Uploaded files are rendered in sandboxes that can't reach the internet. Tokens are stored
as hashes. Database backups are stored separately from the servers, in Cloudflare R2, which encrypts them at rest.
The [security page](/security/) has the details.

## Changes

We'll post changes on this page and update the date at the top. For a change that matters, we'll also tell account
owners by email or in the app before it takes effect.

## Questions

Email [support@visualci.com](mailto:support@visualci.com).
