---
title: VisualCI vs Meticulous
description: VisualCI and Meticulous compared, covering recorded-session testing against your own tests, PDFs and snapshot tests, agent review over MCP, open source and pricing, with sources.
---

_Checked against each product's own pages on 1 December 2026._

Meticulous writes no tests for you to keep. It records sessions in your web app, replays them against the old and new
versions on each pull request, and shows the screenshot and DOM differences. VisualCI compares files your own tests
produce: PDFs, screenshots, and JSON, HTML or text snapshots. Both have an MCP server that lets an agent approve or
reject changes.

## At a glance

| | VisualCI | Meticulous |
| --- | --- | --- |
| Where the tests come from | Your own tests write the files | Meticulous records sessions and replays them |
| Web app screenshots | Yes, taken by your tests | Yes, from replayed sessions in Chromium |
| DOM and network checks | No | Yes |
| PDFs | Yes. Rendered by VisualCI, pages matched by content, a text diff for every page | Not found on Meticulous's site |
| JSON, HTML and text snapshots | Yes. Jest, Vitest, insta, syrupy and rspec-snapshot files upload as they are | Not found on Meticulous's site |
| Mobile and non-web apps | Screenshots you upload | Not found on Meticulous's site |
| Agents review changes over MCP | Yes | Yes, 53 tools |
| Agent skills | Coming | Yes, 10 |
| When a change is found | CI passes and the GitHub check waits for approval. `strict` mode fails CI instead | The check is red until the differences are approved |
| Open source | Server, CLI and fingerprint library, Apache-2.0 | The SDK is ISC; the service isn't open source |
| Self-hosting | Yes, with Postgres, an S3-compatible bucket and a machine for the renderers | Not offered |
| Pricing | Free: {{pricing.free_credits}} credits a month. Team: {{pricing.team_price}} a month for {{pricing.team_credits}} credits | Not published; you book a demo |

## Pricing

**VisualCI** charges credits for work done: {{pricing.credits_snapshot_check}} per snapshot checked, {{pricing.credits_image_diff}} per changed screenshot or PDF page compared, {{pricing.credits_text_diff}}
per changed text snapshot, and {{pricing.credits_rendered_page}} per PDF page drawn. Free has {{pricing.free_credits}} credits a month. Team is {{pricing.team_price}} a month for
{{pricing.team_credits}} credits, with packs of {{pricing.pack_credits}} credits for {{pricing.pack_price}}. Public open source projects get {{pricing.open_source_pool}} credits a
month free, on any plan.

**Meticulous** doesn't publish prices. Its site offers a demo. As of 1 December 2026.

## When to choose Meticulous

- You want coverage of a web app without writing or maintaining tests.
- You want DOM, network and JavaScript coverage information next to the screenshots.
- Your agents should be able to trigger runs and test their own changes before a person sees them.

## When to choose VisualCI

- You already have tests that produce PDFs, screenshots or snapshot files.
- Your product generates documents, or isn't a web app.
- You want published prices and a free plan.
- You want to run the service yourself, under Apache-2.0.

## FAQ

**Do I need to write tests for VisualCI?**
Yes. VisualCI compares what your tests produce: the PDFs your app generates, screenshots from Playwright or a mobile
test, or Jest, Vitest, insta, syrupy and rspec-snapshot files. Meticulous builds its tests from recorded sessions.

**Can agents approve changes in both?**
Yes. Meticulous's MCP server has `approve_diff`, `reject_diff` and `ignore_diff`, and each project decides whether
agents may use them. VisualCI's MCP server approves or rejects each change, and every review is recorded on the build.

## Sources

- [Meticulous homepage](https://www.meticulous.ai/)
- [Meticulous docs](https://app.meticulous.ai/docs)
- [Meticulous MCP server](https://app.meticulous.ai/docs/agents/mcp-server) and [skills](https://app.meticulous.ai/docs/agents/skills)
- [Meticulous blocking checks](https://app.meticulous.ai/docs/make-check-blocking)
- [Meticulous SDK repository](https://github.com/alwaysmeticulous/meticulous-sdk)
- [VisualCI credits and plans](/docs/reference/credits/), [agents](/docs/agents/) and [self-hosting](/docs/self-hosting/)
