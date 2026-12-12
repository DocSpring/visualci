---
title: Credits and plans
description: What a VisualCI build costs in credits, the Free and Team plans, free credits for open source projects, and prepaid credit packs.
---

Builds use credits. Work VisualCI has done before is never done again: a PDF page it has drawn isn't drawn again, and an image it has compared isn't compared again.

| Work | Credits |
| --- | --- |
| A snapshot checked | {{pricing.credits_snapshot_check}} |
| A group of snapshots unchanged since its baseline (runs of 500 or more snapshots) | {{pricing.credits_group_check}} |
| A text diff (a text, JSON or HTML snapshot that changed) | {{pricing.credits_text_diff}} |
| An image diff (a changed page or screenshot) | {{pricing.credits_image_diff}} |
| A PDF page drawn | {{pricing.credits_rendered_page}} |
| A [public gallery](/docs/gallery/) image sent by VisualCI's servers (Cloudflare's cache answers the rest for free) | 1 |

Snapshots a skipped shard didn't send (`--subset`) cost nothing.

## Large suites

A run of 500 or more snapshots sends hashes first. Before sending any files, the CLI sends a hash of the whole run
and one hash per group of names, and VisualCI compares them with the build's baselines:

- **Nothing changed:** the run's hash matches its baseline's, so nothing is sent, and the build costs {{pricing.credits_group_check}} credit.
- **Some groups changed:** each group whose hash matches its baseline costs {{pricing.credits_group_check}} credit, whatever its size, and isn't
  sent. The changed groups' snapshots are sent and charged as usual, 1 per snapshot checked plus any diffs.

A name's group is its path without the last two segments: `pdf/forms/w9/page-1` is in `pdf/forms`. To group by fewer
or more segments, set `group_depth` in [visualci.yml](/docs/reference/config/). A group's snapshots must be sent from
one shard of a sharded build. `VISUALCI_GROUPS=0` turns grouping off, and `VISUALCI_GROUPS=1` uses it for runs of any
size.

For example, 4,000 PDF page screenshots in 300 groups, where one screenshot changed: the 299 unchanged groups cost 299
credits, and the changed group's 14 snapshots cost 14 credits plus 10 for the image diff, 323 in all, instead of 4,010.

## Plans

- **Free:** {{pricing.free_credits}} credits a month. When they're used up, builds stop being compared until the allowance renews at midnight UTC on the 1st.
- **Team:** {{pricing.team_price}} a month for {{pricing.team_credits}} credits, then credit packs. Team's credits renew at midnight UTC on the subscription's billing day each month (the day it started), not on the 1st. Moving from Free to Team mid-month starts Team's month then, with its full {{pricing.team_credits}} credits. Moving back to Free counts every credit used that calendar month, on either plan, against Free's {{pricing.free_credits}}.

## Open source projects

Each organization gets {{pricing.open_source_pool}} credits a month for its open source projects, on any plan. Their builds use these
first, then the plan's credits and packs like any other project. Private projects use the plan's credits. The open
source credits renew on the 1st of each month (UTC) on every plan, even when Team's credits renew on its billing day.

A project is open source when:

- it's linked to a public repository on github.com or gitlab.com with an OSI-approved licence. VisualCI takes the
  licence GitHub or GitLab names; when it can't name one (GitHub says NOASSERTION), VisualCI reads the licence file, which counts when it's an
  OSI-approved licence word for word apart from its copyright lines (a licence with changed terms doesn't). A file that
  points to licences instead of being one also counts when the licences' texts are in the repository word for word: a
  GNU notice in the FSF's own words ("you can redistribute it and/or modify it under the terms of the GNU Lesser General
  Public License…") with the licence's text beside it, or a short summary naming an SPDX expression of OSI licences
  (`SPDX-License-Identifier: MPL-2.0 OR LGPL-2.1-or-later`) with at least the texts that satisfy it, anywhere in the
  repository under a name that says which licence it is (`MPL-2.0.txt`, `LICENSE-LGPL-2.1.txt`). A summary that adds
  a condition of its own doesn't count. A file that is several OSI licences' texts one after another counts too (MIT,
  then a BSD licence for one of its files), with nothing between them but separator lines and, above each later
  licence, a short heading naming the files it covers ("src/icon.png … used under the Chromium license:"). A BSD
  licence may put its copyright holder's name where it says "the copyright holder". A file that offers a choice ("under
  any of the following licenses, at your choice:") counts when one option links to an OSI licence's text in the
  repository and says nothing that narrows it. An OSI licence with a licence exception above or below it that only
  grants more counts too (the GNU GPL with SPDX's CGAL, Classpath or GCC runtime exception, the Apache License with
  the LLVM exception). On gitlab.com, only a licence file that is a licence on its own counts: a notice that points to
  texts elsewhere in the repository needs GitHub for now. VisualCI checks when you link the repository (link it again to
  check now), when GitHub says it changed or GitLab's hourly check sees it made public or private, and once a day. A
  project on a self-managed GitLab never counts as open source.

A project is public exactly when its linked repository is: there's no setting. Link a public repository and the
project is public, so anyone can see its builds and an open source one uses the open source credits at once. If the
repository goes private, the project does too.

Nobody applies. The organization's page and its billing page show the two quotas side by side, each named for the
projects that draw on it: the plan's credits for private projects, and the open source credits for open source ones.
An organization with only open source projects sees only the open source credits, until they're used up for the month
and its builds use the plan's. The MCP server's `get_organization` says the same in `usage.summary`.

The Usage tab shows each project's credits. If a repository's licence changes, the project uses the plan's credits
from then on, and the billing page says so.

A public project shows its builds to everyone, but only its organization's members review them. On GitHub, Maintain
makes a VisualCI admin, so every maintainer can approve by default; to have only some of them approve (or to keep new
maintainers read-only until someone adds them), set [who can approve](/docs/reference/access/#who-can-approve) in the
project's settings.

A large open source project that needs more can ask us (reply to any VisualCI email), and we can raise its limit.

## Credit packs

On Team, a pack is {{pricing.pack_credits}} credits for {{pricing.pack_price}}, paid up front. Pack credits don't expire. Builds use the month's allowance first, then pack credits.

- **Buy packs** on the organization's billing page, 1 to 20 at a time.
- **Automatic reloads** are off until an admin turns them on. Then they buy a pack with the default card (the billing page's Payment methods tab) when fewer than {{pricing.pack_reload_below}} credits are left, up to the number of packs a month the admin chose (1 to {{pricing.pack_max_auto_reload}}). A declined card pauses them until the card is updated and the limit saved again.

An organization that has used its allowance and has no pack credits gets a failed build that says so, instead of a comparison, and its billing contact gets an email once a month with a link to buy a pack (or, on Free, to upgrade). A build that runs out part-way stops there the same way, between batches of snapshots or PDF pages: what it already did is charged, and the rest isn't done. On Free, what a build used past the allowance is never owed. On Team, the next pack pays for it.

The billing contact also gets an email when 80% and 95% of the month's credits are used, once each a month (Account > Notifications turns these off).

`get_organization` over MCP shows the plan, the credits used this month, pack credits and what each thing costs. Choosing a plan and paying stay with a person, in the web app.
