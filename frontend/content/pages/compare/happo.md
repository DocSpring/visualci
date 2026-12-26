---
title: VisualCI vs Happo
description: VisualCI and Happo compared, covering cross-browser rendering, accessibility checks, PDFs and snapshot tests, agent review over MCP and prices, with sources.
---

_Checked against each product's own pages on 1 December 2026; prices rechecked on 26 December 2026._

Happo renders your components and pages in Chrome, Firefox, Safari and Edge, runs accessibility checks with axe-core,
and takes uploaded screenshots from native iOS and Android tests. VisualCI compares files your tests already produce
(PDFs, screenshots, and JSON, HTML or text snapshots). Both let a coding agent review changes over MCP.

## At a glance

| | VisualCI | Happo |
| --- | --- | --- |
| Browser screenshots | Yes. Your tests take them; each platform keeps its own baseline | Yes. Happo renders them in Chrome, Firefox, Safari and Edge, from Storybook, Cypress, Playwright or Vitest |
| Native app screenshots | Uploaded with a platform tag | Uploaded through Happo's API (XCTest, Espresso, swift-snapshot-testing, Paparazzi) |
| Accessibility checks | No | Yes, with axe-core |
| PDFs | Yes. Rendered by VisualCI, pages matched by content, a text diff for every page | Not found on Happo's site |
| JSON, HTML and text snapshots | Yes. Jest, Vitest, insta, syrupy and rspec-snapshot files upload as they are | Not found on Happo's site |
| Agents review changes over MCP | Yes | Yes, 14 tools, on every plan |
| When a change is found | CI passes and the GitHub check waits for approval. `strict` mode fails CI instead | The pull request status turns green when someone signs off |
| Open source | Server, CLI and fingerprint library, Apache-2.0 | The client is MIT, and its development has moved to an internal repository; the service isn't open source |
| Self-hosting | Yes, with Postgres, an S3-compatible bucket and a machine for the renderers | Not offered |
| SSO | Sign in with GitHub | SAML SSO on Pro |
| Free plan | {{pricing.free_credits}} credits a month, plus {{pricing.open_source_pool}} for open source projects | A 14-day trial, then 5,000 snapshots a month on pay as you go |
| Paid plans | Team, {{pricing.team_price}} a month for {{pricing.team_credits}} credits | $4 per 1,000 snapshots past the free 5,000, with no monthly fee, or Team at $199 a month for 66,000 |

## Pricing

**VisualCI** charges credits for work done: {{pricing.credits_snapshot_check}} per snapshot checked, {{pricing.credits_image_diff}} per changed screenshot or PDF page compared, {{pricing.credits_text_diff}}
per changed text snapshot, and {{pricing.credits_rendered_page}} per PDF page drawn. Free has {{pricing.free_credits}} credits a month. Team is {{pricing.team_price}} a month for
{{pricing.team_credits}} credits, with packs of {{pricing.pack_credits}} credits for {{pricing.pack_price}}. Public open source projects get {{pricing.open_source_pool}} credits a
month free, on any plan.

**Happo** starts every account with a 14-day trial. After that, pay as you go has no monthly fee. The first 5,000
snapshots each month are free, then $4 per 1,000, falling to $3 past 66,000. Team is $199 a month for 66,000
snapshots, then $3 per 1,000. Pro is $599 a month for 300,000 and adds SAML SSO. Enterprise starts at $1,499 a month.
Yearly billing is 10% off. Each browser and the accessibility check count as separate snapshots.

For 35,000 screenshots a month with 2,000 changes, VisualCI uses at most {{pricing.screenshot_credits:35000:2000}} credits (less when a run of 500 or more sends only the groups that changed), which fits the {{pricing.team_price}} Team plan. On
Happo's pay-as-you-go plan the same 35,000 snapshots in one browser cost $120. Prices as of 26 December 2026.

## When to choose Happo

- You want the same components rendered in four desktop browsers without running them yourself.
- You want accessibility regressions caught next to visual ones.
- You want to pay only for the snapshots you use, with no monthly fee.

## When to choose VisualCI

- Your app generates PDFs. VisualCI renders each page in one pinned environment, matches pages by content, and gives
  every page a text diff.
- You have Jest, Vitest, insta, syrupy or rspec-snapshot files and want them reviewed outside the test run.
- You want to run the service yourself under Apache-2.0.

## FAQ

**Can an agent approve changes in both?**
Yes. Happo's MCP server and VisualCI's both let an agent read the diffs and approve or reject them, and both record
who approved.

**Does VisualCI render my components in other browsers?**
No. VisualCI compares the screenshots your tests take, with a baseline for each platform you tag. Happo renders them
for you.

## Sources

- [Happo homepage](https://happo.io/) and [pricing](https://happo.io/pricing)
- [Happo MCP server](https://happo.io/mcp)
- [Happo browsers](https://docs.happo.io/docs/browsers) and [getting started](https://docs.happo.io/docs/getting-started)
- [Happo client repository](https://github.com/happo/happo)
- [VisualCI credits and plans](/docs/reference/credits/), [agents](/docs/agents/) and [self-hosting](/docs/self-hosting/)
