---
title: Credits and plans
description: What a VisualCI build costs in credits, the Free and Team plans, free credits for open source projects, and prepaid credit packs.
---

Builds use credits. Work VisualCI has done before is never done again: a PDF page it has drawn isn't drawn again, and an image it has compared isn't compared again.

| Work | Credits |
| --- | --- |
| A snapshot checked | 1 |
| A group of snapshots unchanged since its baseline (runs of 500 or more snapshots) | 1 |
| A text diff (a text, JSON or HTML snapshot that changed) | 5 |
| An image diff (a changed page or screenshot) | 10 |
| A PDF page drawn | 20 |
| A [public gallery](/docs/gallery/) image sent by VisualCI's servers (Cloudflare's cache answers the rest for free) | 1 |

Snapshots carried forward from skipped shards (`--subset`) cost nothing.

## Large suites

A run of 500 or more snapshots is checked by group. Before sending any files, the CLI sends a hash of the whole run
and one hash per group of names, and VisualCI compares them with the build's baselines:

- **Nothing changed:** the run's hash matches its baseline's, so nothing is sent, and the build costs 1 credit.
- **Some groups changed:** each group whose hash matches its baseline costs 1 credit, whatever its size, and isn't
  sent. The changed groups' snapshots are sent and charged as usual, 1 per snapshot checked plus any diffs.

A name's group is its path without the last two segments: `pdf/forms/w9/page-1` is in `pdf/forms`. To group by fewer
or more segments, set `group_depth` in [visualci.yml](/docs/reference/config/). A group's snapshots must be sent from
one shard of a sharded build. `VISUALCI_GROUPS=0` turns grouping off, and `VISUALCI_GROUPS=1` uses it for runs of any
size.

For example, 4,000 PDF page screenshots in 300 groups, where one screenshot changed: the 299 unchanged groups cost 299
credits, and the changed group's 14 snapshots cost 14 credits plus 10 for the image diff, 323 in all, instead of 4,010.

## Plans

- **Free:** 25,000 credits a month. When they're used up, builds stop being compared until the allowance renews on the 1st.
- **Team:** $29 a month for 1,000,000 credits, then credit packs.

## Open source projects

Each organization gets 1,000,000 credits a month for its open source projects, on any plan. Their builds use these
first, then the plan's credits and packs like any other project. Private projects use the plan's credits.

A project is open source when:

- it's linked to a repository on github.com or gitlab.com (not a self-managed GitLab) that's public, with an
  OSI-approved licence. VisualCI checks when you link the repository, when GitHub says it changed, and once a day;
- it's public on VisualCI (Public project, in its settings): anyone can see its builds.

Nobody applies. The billing page shows the open source credits used this month, and the Usage tab shows each
project's credits. If a repository's licence changes, the project uses the plan's credits from then on, and the
billing page says so. Only a project linked to a public repository can be public, so if its repository goes private,
the project is made private too.

A large open source project that needs more can ask us (reply to any VisualCI email): we can raise its
organization's monthly credits until a date. The billing page then shows the raised allowance and when it ends, and
the organization's admins get an email a week before. After that date it's back to the plan's credits.

## Credit packs

On Team, a pack is 500,000 credits for $15, paid up front. Pack credits don't expire. Builds use the month's allowance first, then pack credits.

- **Buy packs** on the organization's billing page, 1 to 20 at a time.
- **Automatic reloads** buy a pack with the default card (the billing page's Payment methods tab) when fewer than 100,000 credits are left. Each organization sets how many packs reloads may buy in a month: 4 by default, 0 to 50.

An organization that has used its allowance and has no pack credits gets a failed build that says so, instead of a comparison. A build that runs out part-way (a large build's PDF pages) stops there the same way: what it already did is charged, and the rest isn't done.

`get_organization` over MCP shows the plan, the credits used this month, pack credits and what each thing costs. Choosing a plan and paying stay with a person, in the web app.
