---
title: VisualCI vs Chromatic
description: VisualCI and Chromatic compared, covering what each one tests, how agents review changes, CI behaviour, open source and prices, with sources.
---

_Checked against each product's own pages on 1 December 2026._

Chromatic is visual testing from the team that maintains Storybook. It renders your stories and tests in its own
browsers (Chrome, Safari, Firefox and Edge) and adds interaction and accessibility tests. VisualCI compares files your
tests already produce: PDFs, screenshots, and JSON, HTML or text snapshots. Your coding agent reviews each change over
MCP.

If your UI lives in Storybook and you want it rendered in four browsers, Chromatic does more for you. If your tests
produce PDFs or snapshot files, or you want a server you can run yourself, VisualCI fits better.

## At a glance

| | VisualCI | Chromatic |
| --- | --- | --- |
| Browser screenshots | Yes. Your tests take them; each platform keeps its own baseline | Yes. Chromatic renders them in its own cloud |
| Real browsers | The ones your tests run | Chrome on Free; Chrome, Safari, Firefox and Edge on paid plans |
| Storybook | No integration. Upload the screenshots your tests take | Yes. Built by the Storybook team |
| Interaction and accessibility tests | No | Yes |
| PDFs | Yes. Rendered by VisualCI, pages matched by content, a text diff for every page | Not found on Chromatic's site |
| JSON, HTML and text snapshots | Yes. Jest, Vitest, insta, syrupy and rspec-snapshot files upload as they are | Not found on Chromatic's site |
| Agents review changes over MCP | Yes | Yes, in beta |
| Agent skills | Coming | Yes |
| When a change is found | CI passes and the GitHub check waits for approval. `strict` mode fails CI instead | The CLI exits 0 by default; an option fails the job until changes are accepted |
| Open source | Server, CLI and fingerprint library, Apache-2.0 | The CLI is MIT; the service isn't open source |
| Self-hosting | Yes, with Postgres, an S3-compatible bucket and a machine for the renderers | Not offered |
| SSO and SOC 2 | Sign in with GitHub. No SAML SSO or SOC 2 report | SOC 2 Type 2; SAML SSO and SCIM on Enterprise |
| Free plan | {{pricing.free_credits}} credits a month, plus {{pricing.open_source_pool}} for open source projects | 5,000 snapshots a month, Chrome only |
| First paid plan | Team, {{pricing.team_price}} a month for {{pricing.team_credits}} credits | Starter, $179 a month for 35,000 snapshots |

## Pricing

**VisualCI** charges credits for work done: {{pricing.credits_snapshot_check}} per snapshot checked, {{pricing.credits_image_diff}} per changed screenshot or PDF page compared, {{pricing.credits_text_diff}}
per changed text snapshot, and {{pricing.credits_rendered_page}} per PDF page drawn. Work done before isn't done or charged again. Free has {{pricing.free_credits}}
credits a month. Team is {{pricing.team_price}} a month for {{pricing.team_credits}} credits, with packs of {{pricing.pack_credits}} credits for {{pricing.pack_price}}. Public open source projects get {{pricing.open_source_pool}} credits a
month free, on any plan.

**Chromatic** charges per snapshot. Free has 5,000 a month. Starter is $179 a month for 35,000, then $0.008 per extra
snapshot. Pro is $399 a month for 85,000. Enterprise is priced by quote. With TurboSnap, a story that didn't change
counts as a fifth of a snapshot.

For 35,000 screenshots a month with 2,000 changes, VisualCI uses at most {{pricing.screenshot_credits:35000:2000}} credits (less when a run of 500 or more sends only the groups that changed), which fits the {{pricing.team_price}} Team plan.
Chromatic's Starter plan at $179 covers the same 35,000 snapshots. Prices as of 1 December 2026.

## When to choose Chromatic

- Your components live in Storybook, and you want them rendered in Chrome, Safari, Firefox and Edge without running
  those browsers yourself.
- You want interaction and accessibility tests in the same tool.
- You need SAML SSO, SCIM or a SOC 2 report today.
- Designers review changes alongside developers, with comments and assigned reviewers.

## When to choose VisualCI

- Your app generates PDFs: invoices, contracts, reports or forms. VisualCI renders each page in one pinned
  environment, so a laptop and CI get the same pixels, and an inserted page shows as one new page.
- You already have Jest, Vitest, insta, syrupy or rspec-snapshot files and want them reviewed outside the test run.
- You want to run the whole service on your own servers, under Apache-2.0.
- Your coding agent opens the pull requests, and you want it to review its own changes over MCP. VisualCI runs no AI
  models of its own, so your files never reach an AI provider through VisualCI.

## FAQ

**Can VisualCI render my Storybook stories?**
No. VisualCI compares screenshots your tests take. Chromatic renders Storybook for you.

**Do both let an AI agent approve changes?**
Yes. Chromatic's MCP server is in beta and can accept or deny tests. VisualCI's MCP server lists builds, shows each
change with its base, head and diff images, and approves or rejects it.

**Does a visual change fail my build?**
Not by default in either. Chromatic's CLI exits 0 when it finds changes. VisualCI's default `review` mode passes CI
and holds the pull request with a pending GitHub check.

**Is VisualCI new?**
Yes. VisualCI started in November 2026. Chromatic has been running for years and lists GitHub, Square, Vercel and
Adobe among its users.

## Sources

- [Chromatic homepage](https://www.chromatic.com/)
- [Chromatic pricing](https://www.chromatic.com/pricing)
- [Chromatic MCP server](https://www.chromatic.com/docs/mcp/) and [agents](https://www.chromatic.com/docs/agents)
- [Chromatic GitHub Actions docs](https://www.chromatic.com/docs/github-actions) (exit code on changes)
- [Chromatic security](https://www.chromatic.com/security)
- [Chromatic CLI repository](https://github.com/chromaui/chromatic-cli)
- [VisualCI credits and plans](/docs/reference/credits/), [agents](/docs/agents/) and [self-hosting](/docs/self-hosting/)
