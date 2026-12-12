---
title: VisualCI vs BackstopJS
description: BackstopJS and VisualCI compared, covering a local screenshot CLI against a hosted review service, baselines, CI behaviour, PDFs, open source and cost, with sources.
---

_Checked against the BackstopJS repository on 1 December 2026._

BackstopJS is an open-source command-line tool. It opens your pages by URL, screenshots them with Puppeteer or
Playwright, compares them with reference images, and writes an HTML report. VisualCI is a service: your tests upload
the PDFs, screenshots and snapshot files they produce, and your coding agent reviews each change on the pull request.

## At a glance

| | VisualCI | BackstopJS |
| --- | --- | --- |
| What it is | A hosted or self-hosted service with a CLI and an MCP server | A command-line tool |
| Who takes the screenshot | Your tests | BackstopJS, by URL and CSS selector |
| Where baselines live | On VisualCI, for each branch | Reference images in your repository |
| When a change is found | CI passes and the GitHub check waits for approval. `strict` mode fails CI instead | The command exits 1, which fails CI |
| Reviewing and approving | Your agent approves over MCP, or a person in the web app; every approval is recorded | An HTML report, then `backstop approve` and a commit |
| PDFs | Yes, with a text diff for every page | No |
| JSON, HTML and text snapshots | Yes | No |
| Licence | Apache-2.0 | MIT |
| Cost | Free: {{pricing.free_credits}} credits a month. Team: {{pricing.team_price}} a month for {{pricing.team_credits}} credits | Free |
| Maintenance | Maintained by DocSpring | The README says it "needs a new maintainer/owner" |

## When to choose BackstopJS

- You want to screenshot a list of URLs with no test code.
- You want everything on your own machine, with no account and no service.
- Reviewing an HTML report and committing new reference images works for your team.

## When to choose VisualCI

- Coding agents open your pull requests and should review visual changes, with a record of what they approved.
- You want CI to stay green while a change waits for review.
- Your app generates PDFs, or your tests write JSON and text snapshots.
- You'd rather not keep reference images in git.

## FAQ

**Can VisualCI take screenshots of my URLs like BackstopJS?**
No. VisualCI compares screenshots your tests take. You can keep BackstopJS or Playwright for capture and upload the
images to VisualCI.

**Is VisualCI free to run myself?**
Yes. The server is Apache-2.0, and the self-hosting guide covers what it needs: Postgres, an S3-compatible bucket and a
machine for the renderers.

## Sources

- [BackstopJS repository and README](https://github.com/garris/BackstopJS)
- [VisualCI screenshots](/docs/screenshots/), [credits and plans](/docs/reference/credits/) and [self-hosting](/docs/self-hosting/)
