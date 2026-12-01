---
title: Credits and plans
description: What a VisualCI build costs in credits, the Free and Team plans, and prepaid credit packs.
---

Builds use credits. Work VisualCI has done before is never done again: a PDF page it has drawn isn't drawn again, and an image it has compared isn't compared again.

| Work | Credits |
| --- | --- |
| A snapshot checked | 1 |
| A text diff (a text, JSON or HTML snapshot that changed) | 5 |
| An image diff (a changed page or screenshot) | 10 |
| A PDF page drawn | 20 |
| A [public gallery](/docs/gallery/) image sent by VisualCI's servers (Cloudflare's cache answers the rest for free) | 1 |

Snapshots carried forward from skipped shards (`--subset`) cost nothing.

## Plans

- **Free:** 25,000 credits a month. When they're used up, builds stop being compared until the allowance renews on the 1st.
- **Team:** $29 a month for 1,000,000 credits, then credit packs.

## Credit packs

On Team, a pack is 500,000 credits for $15, paid up front. Pack credits don't expire. Builds use the month's allowance first, then pack credits.

- **Buy packs** on the organization's billing page, 1 to 20 at a time.
- **Automatic reloads** buy a pack with the card on file when fewer than 100,000 credits are left. Each organization sets how many packs reloads may buy in a month: 4 by default, 0 to 50.

An organization that has used its allowance and has no pack credits gets a failed build that says so, instead of a comparison.

`get_organization` over MCP shows the plan, the credits used this month, pack credits and what each thing costs. Choosing a plan and paying stay with a person, in the web app.
