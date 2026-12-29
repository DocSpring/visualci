---
title: VisualCI vs Lost Pixel
description: Lost Pixel and VisualCI compared, covering who takes the screenshots, baselines, review, thresholds, PDFs and cost, and how to move a Lost Pixel setup across.
---

_Checked against Lost Pixel's repository (v3.22.0, its last release) and its site on 11 December 2026._

Lost Pixel takes screenshots of your Storybook, Ladle or Histoire stories, or of a list of pages, and compares them with
baseline images. Its open-source engine keeps baselines in your repository; its hosted platform added a review UI.
On [22 April 2026](https://web.archive.org/web/20260828130454/https://www.lost-pixel.com/blog/lost-pixel-team-is-joining-figma) Lost Pixel announced that its team is
joining Figma and the product is being sunset, and its repository is archived. It hasn't announced an end date for
the hosted platform.

VisualCI compares the screenshots, PDFs and snapshot files your tests produce, and your coding agent or a person
reviews each change on the pull request. [Moving from Lost Pixel](/docs/screenshots/lost-pixel/) keeps Lost Pixel's
engine for the screenshots and imports your baselines as the first build.

## At a glance

| | VisualCI | Lost Pixel |
| --- | --- | --- |
| Who takes the screenshot | Your tests or any tool (Lost Pixel's engine included), or `@visualci-com/storybook` for every Storybook story | Lost Pixel, from stories or page URLs, in Chromium, Firefox or WebKit |
| Where baselines live | On VisualCI, for each branch | In your repository (`.lostpixel/baseline/`), or on its hosted platform |
| When a change is found | CI passes and the GitHub check waits for approval. `strict` mode fails CI instead | Passes by default; `failOnDifference` fails CI |
| Reviewing and approving | Your agent approves over MCP, or a person in the web app; every approval is recorded | Committing new baselines (`lost-pixel update`), or approve and reject on its platform |
| Thresholds | A colour threshold per pixel, plus `max_changed` as pixels or a percentage | A pixel count or share of the image, with exact colours |
| Masks | Areas by position, and matching PDF text | CSS selectors, painted in when the screenshot is taken |
| PDFs | Yes, with a text diff for every page | No |
| JSON, HTML and text snapshots | Yes | No |
| Forges | GitHub and GitLab | GitHub, for its platform's checks |
| Licence | Apache-2.0 | MIT (the engine) |
| Cost | Free: {{pricing.free_credits}} credits a month, plus {{pricing.open_source_pool}} for public open source projects. Team: {{pricing.team_price}} a month for {{pricing.team_credits}} credits | The engine is free. The platform lists Hobby free, then $100, $250 and $670 a month |
| Status | Maintained by DocSpring | Being sunset; repository archived; last release November 2024 |

## When to keep Lost Pixel

- Its engine already takes your Storybook or page screenshots, and committing baselines works for your team. The engine
  is MIT-licensed and still installs from npm.

## When to choose VisualCI

- You want changes reviewed on the pull request, by your agent or a person, rather than baseline files committed.
- You use Lost Pixel's hosted platform and want a maintained service in its place.
- Your app generates PDFs, or your tests write JSON and text snapshots.
- You use GitLab.

## FAQ

**Can VisualCI take my Storybook screenshots like Lost Pixel?**
Yes. [`@visualci-com/storybook`](/docs/screenshots/storybook/) screenshots every story at each viewport you list and
uploads them. Or keep Lost Pixel's engine to take them and upload the folder it writes:
[Moving from Lost Pixel](/docs/screenshots/lost-pixel/) has the workflow. Ladle and Histoire stay with Lost Pixel's
engine.

**Can I bring my existing baselines?**
Yes. Upload `.lostpixel/baseline/` from CI on your default branch as the first build: it's approved as sent and becomes
the baseline.

## Sources

- [Lost Pixel's announcement](https://web.archive.org/web/20260828130454/https://www.lost-pixel.com/blog/lost-pixel-team-is-joining-figma), [repository](https://github.com/lost-pixel/lost-pixel) and [site (archived)](https://web.archive.org/web/20260828130438/https://www.lost-pixel.com/)
- [VisualCI screenshots](/docs/screenshots/), [visualci.yml](/docs/reference/config/) and [credits and plans](/docs/reference/credits/)
