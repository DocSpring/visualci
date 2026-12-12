---
title: VisualCI vs UI Verify
description: VisualCI and UI Verify (uiverify.ai) compared, covering what each one tests, how agents review changes, the AI judge, CI behaviour, open source and prices, with sources.
---

_Checked against each product's own pages on 1 December 2026._

UI Verify and VisualCI are both built for teams whose pull requests are written by coding agents, and both let the
agent review visual changes over MCP. UI Verify captures your Playwright, Vitest, Bun or Storybook pages and renders
them in its own cloud. An AI judge on its servers labels each change. VisualCI compares files your tests already
produce (PDFs, screenshots, and JSON, HTML or text snapshots) and runs no AI models: your own agent does the review.

## At a glance

| | VisualCI | UI Verify |
| --- | --- | --- |
| Browser screenshots | Yes. Your tests take them; each platform keeps its own baseline | Yes. Captured by its SDKs and rendered in its cloud, in one pinned browser and font set |
| Real browsers | The ones your tests run | Chromium; Firefox and Safari for Storybook projects |
| Storybook | No integration. Upload the screenshots your tests take | Yes, with hosted Storybook for every build |
| Mobile and desktop app screenshots | Yes, uploaded with a platform tag | Yes, uploaded |
| PDFs | Yes. Rendered by VisualCI, pages matched by content, a text diff for every page | Not offered |
| JSON, HTML and text snapshots | Yes. Jest, Vitest, insta, syrupy and rspec-snapshot files upload as they are | Not offered |
| Agents review changes over MCP | Yes | Yes |
| Agent skills | Coming | Yes, 18 |
| AI on the vendor's side | None. Your own agent reviews, so your files never reach an AI provider through VisualCI | An AI judge labels each change as an intended change or a likely regression. 100 to 2,500 reviews a month are included, then $0.03 each |
| When a change is found | CI passes and the GitHub check waits for approval. `strict` mode fails CI instead | The check fails until the change is accepted. The CLI exits 1 unless you pass `--exit-zero-on-changes` |
| Skipping unchanged work | Every file is fingerprinted; anything seen before isn't uploaded, drawn or compared again | Skips stories a change can't affect, from your bundler's dependency graph |
| Open source | Server, CLI and fingerprint library, Apache-2.0 | The CLI, SDKs and skills are MIT; the server isn't public |
| Self-hosting | Yes, with Postgres, an S3-compatible bucket and a machine for the renderers | No guide published |
| SSO and SOC 2 | Sign in with GitHub. No SAML SSO or SOC 2 report | SAML SSO and SCIM on Enterprise. SOC 2 Type II "is planned" |
| Free plan | {{pricing.free_credits}} credits a month, plus {{pricing.open_source_pool}} for open source projects | 10,000 snapshots a month; 50,000 for open-source projects |
| First paid plan | Team, {{pricing.team_price}} a month for {{pricing.team_credits}} credits | Starter, $89 a month for 30,000 snapshots |

## Pricing

**VisualCI** charges credits for work done: {{pricing.credits_snapshot_check}} per snapshot checked, {{pricing.credits_image_diff}} per changed screenshot or PDF page compared, {{pricing.credits_text_diff}}
per changed text snapshot, and {{pricing.credits_rendered_page}} per PDF page drawn. Free has {{pricing.free_credits}} credits a month. Team is {{pricing.team_price}} a month for
{{pricing.team_credits}} credits, with packs of {{pricing.pack_credits}} credits for {{pricing.pack_price}}. Public open source projects get {{pricing.open_source_pool}} credits a
month free, on any plan.

**UI Verify** charges per snapshot: one screen in one browser at one viewport. Free has 10,000 a month. Starter is $89
a month for 30,000 snapshots and 1,000 AI reviews. Pro is $199 a month for 65,000 snapshots and 2,500 AI reviews. Extra
snapshots cost $0.004 and extra AI reviews $0.03. Stories it skips as unchanged aren't billed.

For 35,000 screenshots a month with 2,000 changes, VisualCI uses at most {{pricing.screenshot_credits:35000:2000}} credits (less when a run of 500 or more sends only the groups that changed), which fits the {{pricing.team_price}} Team plan. On UI
Verify's Starter plan the same month is $89 plus $20 for 5,000 extra snapshots, or less when stories are skipped as
unchanged. Prices as of 1 December 2026.

## When to choose UI Verify

- You want screenshots rendered for you in a pinned cloud browser, from Playwright, Vitest, Bun or Storybook.
- You use Storybook and want Firefox and Safari baselines, or a hosted Storybook for every build.
- You want a second opinion from an AI judge on each change before anyone looks at it.
- You want agent skills today: UI Verify publishes 18, including a check your agent can run before it opens a pull
  request.

## When to choose VisualCI

- Your app generates PDFs. VisualCI renders each page in one pinned environment, matches pages by content, and gives
  every page a text diff.
- You have Jest, Vitest, insta, syrupy or rspec-snapshot files and want them reviewed outside the test run.
- You'd rather your files didn't reach an AI provider through your testing service. VisualCI runs no AI models; your
  agent reviews with the code in front of it.
- You want CI to stay green while a change waits for review.
- You want to run the whole service yourself, under Apache-2.0.

## FAQ

**Do both work with Claude Code, Codex and Cursor?**
Yes. Both have a remote MCP server with browser sign-in. An agent can list changes, read the diffs, and accept or
reject them in either.

**What does the AI judge do that VisualCI doesn't?**
It runs a model on UI Verify's servers that reads each change, with the pull request's title and description, and
labels it. It never accepts a change itself. VisualCI leaves that reading to your own coding agent, which has the code
in its context.

**Does UI Verify test PDFs or JSON snapshots?**
No. UI Verify covers browser, Storybook and uploaded app screenshots.

**Is either one open source?**
VisualCI's server, CLI and fingerprint library are Apache-2.0 and can be self-hosted. UI Verify's client tools are
MIT; its rendering, diffing and judging run on its servers.

## Sources

- [UI Verify homepage](https://uiverify.ai/) and [pricing](https://uiverify.ai/pricing)
- [UI Verify for agents](https://uiverify.ai/agents) and [skills](https://uiverify.ai/skills)
- [UI Verify AI judge](https://uiverify.ai/docs/the-ai-judge)
- [UI Verify required checks](https://uiverify.ai/docs/required-checks) and [CLI reference](https://uiverify.ai/docs/cli-reference)
- [UI Verify browsers and Storybook parameters](https://uiverify.ai/docs/storybook-parameters)
- [UI Verify security](https://uiverify.ai/security)
- [UI Verify client repository](https://github.com/uiverify/uiverify)
- [VisualCI credits and plans](/docs/reference/credits/), [agents](/docs/agents/) and [self-hosting](/docs/self-hosting/)
