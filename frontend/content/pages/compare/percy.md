---
title: VisualCI vs Percy
description: VisualCI and Percy (BrowserStack) compared, covering what each one tests, how agents review changes, open source and prices, with sources.
---

_Checked against each product's own pages on 1 December 2026; PDFs rechecked on 11 December 2026._

Percy is BrowserStack's visual testing service. It renders your pages and Storybook components across browsers and
screen sizes, and App Percy covers mobile apps on real devices. VisualCI compares files your tests already produce
(PDFs, screenshots, and JSON, HTML or text snapshots) and your coding agent reviews each change over MCP.

## At a glance

| | VisualCI | Percy |
| --- | --- | --- |
| Browser screenshots | Yes. Your tests take them; each platform keeps its own baseline | Yes. Percy renders them across browsers and widths, from Storybook, Playwright, Selenium and other SDKs |
| Mobile apps | Screenshots you upload, with a platform tag | App Percy, with real devices on the Desktop & Mobile plan |
| PDFs | Yes. Rendered by VisualCI, pages matched by content, a text diff for every page, with page ranges | Yes. One screenshot per page, compared as images, with page ranges; up to 50 MB and 250 pages a call. No text diff |
| Word, Excel and PowerPoint | DOCX, XLSX, PPTX, ODT, ODS and ODP, converted to PDF by a pinned LibreOffice on VisualCI's renderer | PDFs only |
| JSON, HTML and text snapshots | Yes. Jest, Vitest, insta, syrupy and rspec-snapshot files upload as they are | Not found on Percy's pages |
| Agents review changes over MCP | Yes | Yes, through BrowserStack's MCP server, with a Percy licence |
| AI on the vendor's side | None. Your own agent reviews | A Visual Review Agent highlights the changes that matter, and AI summaries of changes |
| Review | Side by side, diff image, slider or onion skin, approve or reject | Approve or request changes, grouped snapshots, Jira and Figma integrations |
| Open source | Server, CLI and fingerprint library, Apache-2.0 | The CLI is public; the service isn't open source |
| Self-hosting | Yes, with Postgres, an S3-compatible bucket and a machine for the renderers | Not offered |
| SSO | Sign in with GitHub | On Enterprise |
| Free plan | {{pricing.free_credits}} credits a month, plus {{pricing.open_source_pool}} for open source projects | 5,000 screenshots a month |
| First paid plan | Team, {{pricing.team_price}} a month for {{pricing.team_credits}} credits | Desktop, $199 a month billed annually for 10,000 screenshots |

## Pricing

**VisualCI** charges credits for work done: {{pricing.credits_snapshot_check}} per snapshot checked, {{pricing.credits_image_diff}} per changed screenshot or PDF page compared, {{pricing.credits_text_diff}}
per changed text snapshot, and {{pricing.credits_rendered_page}} per PDF page drawn. Free has {{pricing.free_credits}} credits a month. Team is {{pricing.team_price}} a month for
{{pricing.team_credits}} credits, with packs of {{pricing.pack_credits}} credits for {{pricing.pack_price}}. Public open source projects get {{pricing.open_source_pool}} credits a
month free, on any plan.

**Percy** charges per screenshot. Free has 5,000 a month. Desktop starts at $199 a month, billed annually, for 10,000
screenshots, with 25,000 and custom tiers; extra screenshots cost $0.036. Desktop & Mobile starts at $599 a month,
billed annually, with extra screenshots at $0.048. Enterprise is priced by quote.

For 35,000 screenshots a month with 2,000 changes, VisualCI uses at most {{pricing.screenshot_credits:35000:2000}} credits (less when a run of 500 or more sends only the groups that changed), which fits the {{pricing.team_price}} Team plan. On
Percy, that volume is above the Desktop plan's 10,000 and 25,000 tiers. Prices as of 1 December 2026.

## When to choose Percy

- You want screenshots rendered for you across browsers and screen widths.
- You test mobile apps and want real devices.
- You already use BrowserStack, or need an enterprise contract with SSO and an uptime SLA.
- You want AI to point reviewers at the changes that matter.

## When to choose VisualCI

- Your app generates PDFs. Both compare each page's image. VisualCI also renders every page in one pinned
  environment, matches pages by content (an inserted page shows as inserted, not as every later page changed), and
  gives every page a text diff.
- You have Jest, Vitest, insta, syrupy or rspec-snapshot files and want them reviewed outside the test run.
- You want your coding agent to review changes, with no AI run on the testing service's side.
- You want to run the service yourself, under Apache-2.0.
- Cost per screenshot matters: Team is {{pricing.team_price}} a month for {{pricing.team_credits}} credits.

## FAQ

**Can an AI agent approve Percy builds?**
Yes. BrowserStack's MCP server has a `managePercyBuildApproval` tool, and it needs a Percy licence. VisualCI's MCP
server is included on every plan, Free too.

**Does Percy test PDFs?**
Yes. Percy's PDF testing turns each page into a snapshot named `<name> | Page N` and compares it as an image
([Percy's docs](https://www.browserstack.com/docs/percy/references/pdf-testing)). VisualCI compares each page's image
too, and adds a text diff for every page and pages matched by content.

**Does Percy render screenshots for me?**
Yes. Percy captures your pages and renders them in its browsers. VisualCI compares screenshots your own tests take,
and renders PDFs itself.

**Is VisualCI new?**
Yes. VisualCI started in November 2026. Percy is part of BrowserStack, which lists more than 50,000 customers.

## Sources

- [Percy](https://www.browserstack.com/percy)
- [Percy pricing](https://www.browserstack.com/pricing?product=percy)
- [Percy AI agents](https://www.browserstack.com/percy/ai-agents)
- [BrowserStack MCP server: Percy tools](https://www.browserstack.com/docs/browserstack-mcp-server/tools/percy)
- [Percy CLI repository](https://github.com/percy/cli)
- [Percy PDF testing](https://www.browserstack.com/docs/percy/references/pdf-testing)
- [VisualCI credits and plans](/docs/reference/credits/), [agents](/docs/agents/) and [self-hosting](/docs/self-hosting/)
