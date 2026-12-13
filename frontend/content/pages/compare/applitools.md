---
title: VisualCI vs Applitools
description: VisualCI and Applitools compared, the two visual testing services that check PDFs, covering how each compares, agent review over MCP, open source, self-hosting and prices, with sources.
---

_Checked against each product's own pages on 1 December 2026._

Applitools is visual AI testing for web, native mobile, PDFs, Storybook and Figma, with functional and accessibility
testing for enterprise and regulated teams. VisualCI is a smaller, open-source service for PDFs, screenshots and
snapshot tests, reviewed by your coding agent over MCP. They're the two services here that check PDFs, and they do it
differently: Applitools compares with Visual AI, VisualCI with pixel and text diffs.

## At a glance

| | VisualCI | Applitools |
| --- | --- | --- |
| Web screenshots | Yes. Your tests take them; each platform keeps its own baseline | Yes, across browsers and devices |
| Native mobile apps | Screenshots you upload, with a platform tag | Yes; real iOS and Android devices as an Enterprise add-on |
| PDFs | Rendered by VisualCI with PDFBox or mutool, pages matched by content, a text diff for every page, and a choice of pages to compare | Checked against a baseline with Visual AI, with text checks on chosen pages and fillable form fields |
| Word, Excel and PowerPoint | DOCX, XLSX, PPTX, ODT, ODS and ODP, converted to PDF by a pinned LibreOffice on VisualCI's renderer | ImageTester, a command-line tool, converts DOC, DOCX, XLS, XLSX, PPT and PPTX to PDF with a LibreOffice you install |
| JSON, HTML and text snapshots | Yes. Jest, Vitest, insta, syrupy and rspec-snapshot files upload as they are | Not found on Applitools' pages |
| Storybook and Figma | No | Yes |
| How images are compared | Pixel diffs with a threshold and an anti-aliasing setting | Visual AI |
| Agents review changes over MCP | Yes | Yes (`@applitools/mcp`) |
| AI on the vendor's side | None. Your own agent reviews | Visual AI on every comparison |
| Open source | Server, CLI and fingerprint library, Apache-2.0 | No |
| Self-hosting | Yes, with Postgres, an S3-compatible bucket and a machine for the renderers | Private cloud, or on-premises as an Enterprise add-on |
| SSO and compliance | Sign in with GitHub. No SAML SSO or SOC 2 report | SOC 2 Type II and ISO 27001; SAML SSO on Enterprise, an add-on on Professional |
| Free plan | {{pricing.free_credits}} credits a month, plus {{pricing.open_source_pool}} for open source projects | A free trial |
| First paid plan | Team, {{pricing.team_price}} a month for {{pricing.team_credits}} credits | Starter, $667 a month, paid annually |

## Pricing

**VisualCI** charges credits for work done: {{pricing.credits_snapshot_check}} per snapshot checked, {{pricing.credits_image_diff}} per changed screenshot or PDF page compared, {{pricing.credits_text_diff}}
per changed text snapshot, and {{pricing.credits_rendered_page}} per PDF page drawn. Free has {{pricing.free_credits}} credits a month. Team is {{pricing.team_price}} a month for
{{pricing.team_credits}} credits, with packs of {{pricing.pack_credits}} credits for {{pricing.pack_price}}. Public open source projects get {{pricing.open_source_pool}} credits a
month free, on any plan.

**Applitools** has a free trial and no free plan. Starter is $667 a month, paid annually, for 100,000 component
checkpoints or 1,000 page checkpoints, with unlimited users. Professional and Enterprise are priced by quote.

A month of 5,000 PDF pages costs at most {{pricing.pdf_page_credits:5000}} credits on VisualCI, even if every page were new and changed: {{pricing.credits_rendered_page}} to
draw each page, {{pricing.credits_image_diff}} to compare it, and {{pricing.credits_snapshot_check}} per document checked. That fits the {{pricing.team_price}} Team plan. Pages VisualCI has drawn
before aren't drawn again. Prices as of 1 December 2026.

## When to choose Applitools

- You need one vendor for web, native mobile, PDFs, Storybook and Figma, with functional and accessibility tests.
- You want Visual AI to ignore noise that a pixel diff would flag.
- You need SOC 2 Type II, ISO 27001, SAML SSO, a private cloud or on-premises deployment, with an enterprise contract.

## When to choose VisualCI

- PDFs are most of what you test, and you want a text diff for every page and an inserted page shown as one new page.
- You want a free plan, or a paid plan at {{pricing.team_price}} a month.
- You want the source code, and to run the service yourself under Apache-2.0.
- You have Jest, Vitest, insta, syrupy or rspec-snapshot files and want them reviewed with your PDFs and screenshots.

## FAQ

**Do both test PDFs?**
Yes. Applitools compares PDF pages with Visual AI. VisualCI renders each page with a pinned renderer and its fonts,
compares the pixels, and diffs the text.

**Can agents review changes in both?**
Yes. Both have MCP servers that let an agent accept or reject changes.

**Is VisualCI new?**
Yes. VisualCI started in November 2026. Applitools has been running for years and lists banks and healthcare
companies among its customers.

## Sources

- [Applitools homepage](https://applitools.com/) and [pricing](https://applitools.com/pricing/)
- [Applitools PDF testing](https://applitools.com/solutions/pdf-testing/)
- [Applitools ImageTester](https://github.com/applitools/ImageTester)
- [Applitools MCP server](https://applitools.com/platform/create/)
- [VisualCI credits and plans](/docs/reference/credits/), [PDFs](/docs/pdfs/), [agents](/docs/agents/) and [self-hosting](/docs/self-hosting/)
