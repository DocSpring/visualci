---
title: Pricing
description: VisualCI's plans and what a build costs. Free has {{pricing.free_credits}} credits a month, and Team is {{pricing.team_price}} a month for {{pricing.team_credits}}. Open source projects get {{pricing.open_source_pool}} credits a month on any plan.
---

VisualCI charges credits for the work a build does. A screenshot that didn't change costs {{pricing.credits_snapshot_check}} credit. Work VisualCI
has done before is never charged again, so a PDF page it has already drawn isn't drawn or charged a second time.

Every plan has every feature, with no limit on people or projects. [Start with the quick start](/docs/quick-start/):
a new organization starts on Free, with no card.

## Plans

| | Free | Team |
| --- | --- | --- |
| Price | $0 | {{pricing.team_price}} a month |
| Credits each month | {{pricing.free_credits}} | {{pricing.team_credits}} |
| When the month's credits run out | Builds aren't compared until the 1st | Credit packs: {{pricing.pack_credits}} credits for {{pricing.pack_price}} |
| Open source projects | {{pricing.open_source_pool}} more credits a month | {{pricing.open_source_pool}} more credits a month |

Pack credits don't expire. An admin can buy packs on the organization's billing page, or turn on automatic reloads.

## What a build costs

| Work | Credits |
| --- | --- |
| A snapshot checked, changed or not | {{pricing.credits_snapshot_check}} |
| A changed screenshot or PDF page compared | {{pricing.credits_image_diff}} |
| A changed text, JSON or HTML snapshot compared | {{pricing.credits_text_diff}} |
| A PDF page drawn | {{pricing.credits_rendered_page}} |

A PDF page's text diff comes with the page at no extra cost. In a run of 500 or more snapshots, each group of
snapshots that didn't change costs {{pricing.credits_group_check}} credit, however many it holds. [Credits and plans](/docs/reference/credits/) has the
details.

## What a month costs

Most visual testing services charge for each screenshot. These suites show what the same work uses in credits.

{{pricing.examples}}

A PDF that changes is drawn again, every page of it. A PDF that didn't change costs {{pricing.credits_snapshot_check}} credit.

## Free for open source

A project linked to a public github.com or gitlab.com repository with an OSI-approved licence is open source. Each
organization gets {{pricing.open_source_pool}} credits a month for its open source projects, on Free and on Team. Nobody
applies: VisualCI reads the licence when you link the repository. [Open source projects](/docs/reference/credits/#open-source-projects) says
which licences count.

## Free without an account

[Local VisualCI](/docs/local/) compares your screenshots and PDFs with references committed to your repository. It
runs in the CLI, on your machine and in your CI. Nothing is uploaded, so it needs no account and uses no credits.

## Free to self-host

The server is open source under Apache-2.0. [Self-hosting](/docs/self-hosting/) needs Postgres, an S3-compatible
bucket and a machine for the renderers. A self-hosted server has no plans or credits.

## Questions

### What does a credit pay for?

The work a build does: checking each snapshot, comparing what changed, and drawing PDF pages. Comparing an image is
cheap. Drawing a PDF page costs the most, so VisualCI keeps every page it draws and never charges for the same page
twice.

### Do unused credits carry over?

A plan's credits don't: each month starts with its full allowance. Pack credits don't expire, and builds use them
after the month's allowance.

### What happens when a month's credits run out?

The build that ran out says so. On Free, builds aren't compared again until the allowance renews at midnight UTC on the 1st.
What a build used past the allowance is never owed. On Team, buy a pack, or let automatic reloads buy one.

### Does a renderer update cost me anything?

No. When VisualCI updates the renderer that draws PDF pages, it draws your pages again for free.

### Can I change plans in the middle of a month?

Yes. Moving from Free to Team starts Team's month that day, with all {{pricing.team_credits}} credits. Team's credits then
renew on that day each month.

### How do I pay?

By card, on the organization's billing page. Choosing a plan and paying are done by a person in the web app, never by
an agent.
