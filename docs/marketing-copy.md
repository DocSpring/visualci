# VisualCI marketing copy

The copy for listings, profiles and launch posts. Change it here first, then update the marketing kit in the DocSpring
vault (`VisualCI/marketing-kit/`), where `facts.md` gives the source of every claim and `submissions.md` the text for
each site.

Rules:

- Say only what's live. Anything planned is "coming". VisualCI is pre-launch and has no outside users yet: no
  testimonials, customer logos or usage numbers.
- Plain, short sentences. Agents approve and reject changes; people set the rules and read the record.
- State facts about the products, never our own journey: no "most tools now do X", "the differences that hold up" or
  "on any page we found". A reader doesn't care what we used to think (Nathan, 1 Dec 2026).
- Prices may be quoted: they're public on the site.
- "VisualCI": capital V, C and I, one word. Never "Visual CI" or "VisualCi". The GitHub App's display name is
  "VisualCI.com" because GitHub App names are unique.

## Names and links

| | |
| --- | --- |
| Name | VisualCI |
| Website | https://visualci.com |
| Web app | https://app.visualci.com (sign in with GitHub) |
| Docs | https://visualci.com/docs/ (every page also as Markdown: add `.md`) |
| For agents | https://visualci.com/llms.txt and https://visualci.com/llms-full.txt |
| MCP server | `https://mcp.visualci.com/mcp` (Streamable HTTP, OAuth sign-in; tokens for CI) |
| API | `https://api.visualci.com/api/v1` |
| Pricing | https://visualci.com/#pricing and https://visualci.com/docs/reference/credits/ |
| Source | https://github.com/DocSpring/visualci (Apache-2.0) |
| CLI install | `curl -fsSL https://visualci.com/install.sh \| sh` (Linux and macOS) |
| Ruby helpers | https://rubygems.org/gems/visualci |
| GitHub App | https://github.com/apps/visualci-com |
| Maker | DocSpring, Inc. |

## Taglines

Pick by the space the form gives.

- **Headline (the site's):** Visual and snapshot testing for AI agents
- **Under 40 characters:** Snapshot testing for AI agents
- **Under 60:** Visual and snapshot testing for AI agents
- **Under 80:** Visual and snapshot tests that your coding agent reviews over MCP
- **Under 100:** PDFs, screenshots and snapshot tests, diffed in CI and reviewed by your coding agent over MCP

## Descriptions

### Short (under 160 characters)

> VisualCI diffs the PDFs, screenshots and snapshots your tests produce. Changes don't fail CI: your coding agent
> reviews each one over MCP.

### Medium (about 300 characters)

> VisualCI checks the PDFs, screenshots and snapshot tests your CI produces and compares them with approved baselines.
> A change doesn't fail the build. The pull request's check waits while your coding agent reads the diff over MCP,
> then approves it, or fixes the code and pushes again.

### Long (about 1,000 characters)

> VisualCI is visual and snapshot testing for teams whose code is written by AI agents.
>
> Your tests send PDFs, browser and mobile screenshots, images, and JSON, HTML or text snapshots to VisualCI from any
> CI provider. VisualCI compares each one with its approved baseline. A change doesn't fail the build. The pull
> request's GitHub check waits while your coding agent lists the changed snapshots over MCP, looks at the base, head
> and diff images, and reads the text and JSON diffs. Then it approves the change as the new baseline, or fixes the
> code and pushes again. Every approval is recorded on the build.
>
> PDFs are rendered on VisualCI's side, in one pinned environment with its fonts, so a laptop and a CI machine get
> the same pixels. Pages are matched by content, so an inserted page shows as one new page. Each page also gets a
> text diff.
>
> Existing Jest, Vitest, insta, syrupy and rspec-snapshot files upload as they are. The server and CLI are open source
> under Apache-2.0.

## Features

Each line stands alone, for forms with a features list.

- Changes don't fail CI. The GitHub check waits until the change is approved.
- An MCP server for coding agents: list builds, read each change, approve or reject it.
- Runs no AI models of its own: your agent does the reviewing, so your files never go to an AI provider through
  VisualCI.
- Base, head and diff images for every changed page or screenshot, with the changed regions boxed.
- Text, JSON and HTML snapshots, compared by content. Reordered keys and attributes count as unchanged.
- Uploads existing Jest, Vitest, insta, syrupy and rspec-snapshot files.
- Ignore rules for volatile values, by JSON path or by regular expression.
- PDFs rendered in one pinned environment (PDFBox or mutool, with its fonts), from 36 to 600 dpi.
- Pages matched by content: an inserted page shows as one new page, and lines that moved to another page are listed.
- A text diff for every PDF page.
- Browser and mobile screenshots keep a baseline per platform, with a colour threshold for anti-aliasing.
- Anything VisualCI has seen before is never uploaded or compared again.
- Three modes: `review` (the check waits), `strict` (CI fails on any unapproved change) and `wait` (the CI job waits
  for the decision).
- Local runs on a laptop, with their own baselines and no GitHub check.
- Works with any CI provider; reads the commit, branch and pull request from GitHub Actions, CircleCI, Buildkite,
  GitLab CI, Jenkins, Bitbucket, Semaphore and Travis CI.
- Parallel CI jobs share one build.
- Ruby helpers for RSpec (`visualci` gem).
- Open source under Apache-2.0: server, CLI and fingerprint library. Self-hostable with Postgres, an S3-compatible
  bucket and a machine for the renderers.

## Pricing

- **Free:** 25,000 credits a month.
- **Team:** $29 a month for 1,000,000 credits. More credits cost $15 for 500,000.
- **Open source:** 1,000,000 credits a month for public open source projects, on any plan (a public GitHub or GitLab repository
  with an OSI-approved licence, and a public project on VisualCI). Nobody applies.
- **Open source:** 1,000,000 credits a month for public open source projects, on any plan. Automatic: VisualCI checks
  with GitHub that the repository is public with an OSI-approved licence. Their builds are public. Use this line in open
  source directories (awesome lists, OpenAlternative): "Free for open source: 1,000,000 credits a month for public open source projects, on any plan."
- Credits: 1 per snapshot checked, 5 per text diff, 10 per image diff, 20 per PDF page drawn. Work VisualCI has done
  before costs nothing.

For a pricing field with fixed options: "Freemium".

## Categories and tags

- **Primary:** Visual regression testing; snapshot testing
- **Also:** Developer tools, testing, continuous integration, AI coding agents, MCP servers, PDF testing, QA
- **Tags:** visual-regression, snapshot-testing, mcp, ai-agents, ci, pdf, screenshots, testing, devtools, open-source

## Who it's for

- Teams whose coding agents (Claude Code, Codex, Cursor and others) open pull requests and need to review their own
  visual and snapshot changes.
- Teams that generate PDFs (invoices, contracts, reports, forms) and want to see every page that changed.
- Teams whose CI is slowed by snapshot failures that someone has to update by hand.

## How it works (three steps)

1. Your tests write PDFs, screenshots and snapshot files. The `visualci` CLI uploads them from CI.
2. VisualCI compares each one with its baseline. CI stays green; the pull request's check waits if anything changed.
3. Your coding agent reads each change over MCP and approves it, or fixes the code and pushes again.

## FAQ

**Does a visual change fail my build?**
No, by default. The CI job passes and the GitHub check stays pending until the change is approved. Projects that
want CI to fail on any change can use `strict` mode.

**Does VisualCI send my files to an AI?**
No. VisualCI runs no AI models and never sends your content to an AI provider. Your own coding agent does the
reviewing, over MCP, with the AI provider you already use.

**Who approves changes?**
Your coding agent, over MCP, after checking the change against the code. Changes can also be approved in the web
app. Every approval is recorded on the build.

**Which agents work with it?**
Any agent that can use a remote MCP server, such as Claude Code, Codex and Cursor. It signs in with OAuth in the
browser; CI and scripts can use a VisualCI token instead.

**What can I send?**
PDFs, PNG, JPEG and WebP screenshots and images, and JSON, HTML or plain-text snapshots. Existing Jest, Vitest, insta,
syrupy and rspec-snapshot files upload as they are.

**Why does VisualCI render PDFs itself?**
A Mac and a Linux CI machine rasterize the same PDF differently. VisualCI renders every page with one pinned renderer
and its fonts, so a laptop and CI get the same pixels and the same baseline.

**Which CI providers does it support?**
Any. The CLI reads the commit, branch and pull request from GitHub Actions, CircleCI, Buildkite, GitLab CI, Jenkins,
Bitbucket, Semaphore and Travis CI, and from environment variables elsewhere. The GitHub check needs the VisualCI
GitHub App on the repository.

**What does it cost?**
Free: 25,000 credits a month. Team: $29 a month for 1,000,000 credits. More credits cost $15 for 500,000.
Public open source projects get 1,000,000 credits a month free, on any plan. Free for
open source: 1,000,000 credits a month for public open source projects, on any plan.

**Is it open source?**
Yes. The server, CLI and fingerprint library are Apache-2.0, in https://github.com/DocSpring/visualci. Self-hosting
needs Postgres, an S3-compatible bucket and a machine for the renderers.

**Who makes it?**
DocSpring, which has generated PDFs for its customers since 2017. VisualCI grew out of DocSpring's own PDF test
suites, and DocSpring is its first user.

## Profile text

**Bio (160 characters):**

> Visual and snapshot testing for AI agents. PDFs, screenshots and snapshot tests, reviewed by your coding agent over
> MCP. By DocSpring.

**GitHub organization or repository description (350 characters):**

> Visual and snapshot testing for AI agents. Diffs the PDFs, screenshots and JSON, HTML and text snapshots your tests
> produce. Changes don't fail CI: your coding agent reviews each one over MCP. Server, CLI and fingerprint library,
> Apache-2.0.

## Alternatives

What people compare VisualCI with, and the honest difference. Name competitors only in comparison fields and
"alternatives" lists, never in a headline. Chromatic and Applitools also have MCP servers (checked on Talira, 1 Dec 2026),
so "the only one with MCP" is never true.

| Tool | What it is | How VisualCI differs |
| --- | --- | --- |
| Percy (BrowserStack) | Hosted visual testing for browser screenshots | PDFs rendered server-side and text snapshots; changes don't fail CI; open source |
| Chromatic | Visual testing for Storybook, Playwright and Cypress, with an MCP server | PDFs and JSON, HTML and text snapshots; open source and self-hostable; Team is $29 a month |
| Argos | Visual testing for screenshots, open source | PDFs rendered server-side, page matching by content, text diffs per page |
| Applitools | Visual AI testing for web, mobile, desktop and PDF, with an MCP server | Open source and self-hostable; text snapshots; a free plan, where Applitools has a free trial and annual plans |
| Happo, Meticulous | Screenshot testing services | PDFs and data snapshots |
| BackstopJS, reg-suit, jest-image-snapshot, Playwright `toHaveScreenshot` | Libraries that compare screenshots in the test run | Snapshots are reviewed outside the build, with a recorded approval, instead of failing the test |
| diff-pdf, pdf-visual-diff | Local PDF comparison tools | Pinned rendering in CI, baselines per branch, review and history |
