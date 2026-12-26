---
title: VisualCI vs Argos
description: VisualCI and Argos compared, two open-source visual testing services, covering screenshots, text snapshots, PDFs, agent review over MCP, CI behaviour and prices, with sources.
---

_Checked against each product's own pages on 1 December 2026; prices rechecked on 26 December 2026._

Argos and VisualCI are both open-source visual testing services, and both let coding agents approve or reject changes
over MCP. Neither runs AI to decide what changed: both use deterministic pixel and text diffs. Argos has a mature
review app and integrations for Playwright, Storybook, Vitest, Cypress, Puppeteer and WebdriverIO. VisualCI adds PDFs,
rendered on its side, and uploads the snapshot files your tests already write.

## At a glance

| | VisualCI | Argos |
| --- | --- | --- |
| Browser screenshots | Yes. Your tests take them; each platform keeps its own baseline | Yes, with SDKs for Playwright, Storybook, Vitest, Cypress, Puppeteer and WebdriverIO |
| PDFs | Yes. Rendered by VisualCI, pages matched by content, a text diff for every page | Not found on Argos's site |
| Text snapshots | JSON, HTML and plain text. Jest, Vitest, insta, syrupy and rspec-snapshot files upload as they are | Markdown, JSON, YAML, XML, HTML, CSS, JS and plain text, plus Playwright ARIA snapshots |
| Agents review changes over MCP | Yes | Yes, with up to 71 tools |
| Agent skills | Coming | Yes |
| AI on the vendor's side | None | None: "comparisons are deterministic pixel and text diffs" |
| When a change is found | CI passes and the GitHub check waits for approval. `strict` mode fails CI instead | The check reports failure until someone approves or rejects. It can report pending instead |
| Flaky screenshots | A threshold and an anti-aliasing setting; ignore rules for text | A flakiness score per test, ignore by diff fingerprint, auto-ignore of recurring flakes |
| Review | Side by side, diff image, slider or onion skin, approve or reject | Side by side and overlay, comments pinned to pixels, several reviewers, a PR comment |
| Forges | GitHub checks | GitHub and GitLab |
| Open source | Server, CLI and fingerprint library, Apache-2.0 | The whole platform, MIT |
| Self-hosting | Yes, with a guide | The repository has a Dockerfile; no self-hosting guide is published |
| SSO | Sign in with GitHub | GitHub SSO ($50 a month) and SAML SSO with SCIM ($200 a month) on Pro |
| Free plan | {{pricing.free_credits}} credits a month, plus {{pricing.open_source_pool}} for open source projects | Hobby: 5,000 screenshots a month |
| First paid plan | Team, {{pricing.team_price}} a month for {{pricing.team_credits}} credits | Pro, $100 a month for 35,000 screenshots |

## Pricing

**VisualCI** charges credits for work done: {{pricing.credits_snapshot_check}} per snapshot checked, {{pricing.credits_image_diff}} per changed screenshot or PDF page compared, {{pricing.credits_text_diff}}
per changed text snapshot, and {{pricing.credits_rendered_page}} per PDF page drawn. Free has {{pricing.free_credits}} credits a month. Team is {{pricing.team_price}} a month for
{{pricing.team_credits}} credits, with packs of {{pricing.pack_credits}} credits for {{pricing.pack_price}}. Public open source projects get {{pricing.open_source_pool}} credits a
month free, on any plan.

**Argos** charges per screenshot. Hobby is free for 5,000 a month. Pro is $100 a month for 35,000, then $0.003 each
($0.0015 for Storybook screenshots), with a 14-day trial. Enterprise is priced by quote. Agent use isn't charged
separately.

For 35,000 screenshots a month with 2,000 changes, VisualCI uses at most {{pricing.screenshot_credits:35000:2000}} credits (less when a run of 500 or more sends only the groups that changed), which fits the {{pricing.team_price}} Team plan. Argos
Pro covers the same month for $100. Prices as of 26 December 2026.

## When to choose Argos

- You want ready-made SDKs for Playwright, Cypress, Storybook, Vitest, Puppeteer or WebdriverIO.
- Your code is on GitLab and you want the check there.
- Flaky screenshots are a problem and you want them scored and ignored automatically.
- Several people review together, with comments on the image.
- You want Playwright ARIA snapshots or YAML and Markdown diffs.

## When to choose VisualCI

- Your app generates PDFs. VisualCI renders each page in one pinned environment, so a laptop and CI get the same
  pixels, and an inserted page shows as one new page.
- You have Jest, Vitest, insta, syrupy or rspec-snapshot files and want them reviewed outside the test run.
- You want CI to stay green while a change waits for review.
- You want a documented way to run the service yourself.
- Your prices are driven by volume: Team is {{pricing.team_price}} a month for {{pricing.team_credits}} credits.

## FAQ

**Are both open source?**
Yes. Argos's platform is MIT. VisualCI's server, CLI and fingerprint library are Apache-2.0.

**Can agents review changes in both?**
Yes. Both have a remote MCP server with OAuth. Argos also publishes agent skills; VisualCI's are coming.

**Does either use AI to compare images?**
No. Both compare pixels and text deterministically and leave the judgement to a person or their agent.

## Sources

- [Argos homepage](https://argos-ci.com/) and [pricing](https://argos-ci.com/pricing)
- [Argos for AI agents](https://argos-ci.com/ai-agents)
- [Argos GitHub integration](https://argos-ci.com/docs/learn/integrations/github-integration.md) (check status)
- [Argos flaky test detection](https://argos-ci.com/docs/learn/reliability-and-flakiness/flaky-test-detection.md)
- [Argos repository](https://github.com/argos-ci/argos)
- [VisualCI credits and plans](/docs/reference/credits/), [agents](/docs/agents/) and [self-hosting](/docs/self-hosting/)
