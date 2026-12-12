# VisualCI

Visual regression testing for documents, browsers and apps. Send a PDF, a page snapshot or a screenshot from CI or
your laptop; VisualCI renders it in one pinned environment, skips anything whose hash it has seen, diffs the rest
page by page, and waits for your approval in the pull request.

Other snapshot tests get the same review: JSON (compared with keys sorted), HTML (attributes sorted, whitespace
collapsed) and plain text, including the snapshot files Jest, Vitest, insta, syrupy and rspec-snapshot already write.
A changed snapshot doesn't fail the build; the GitHub check stays pending until someone approves it.

```sh
export VISUALCI_BUILD_ID=$(visualci build create)
visualci upload spec/artifacts                       # PDFs, screenshots, .json, .html, .txt
visualci upload --from auto src tests                # Jest/Vitest/insta .snap and syrupy .ambr files, one per test
visualci build finalize
```

Volatile values (timestamps, generated IDs) are ignored per project with JSON paths (`$.generated_at`,
`$.items[*].id`, `$..request_id`) and regular expressions, on the project's Settings tab or with the MCP server's
`update_project`. Agents read the diffs over MCP: `get_snapshot` returns the changes by JSON path and a unified diff.

Local VisualCI needs no account: when the references are committed to the repository, the CLI compares the tests'
files with them on your machine and in CI, `visualci review` approves changes in your browser, and the GitHub Action
comments on pull requests. See https://visualci.com/docs/local/.

```sh
visualci init        # finds where tests write screenshots and PDFs, and their references
visualci verify      # compares them: exit 1 when something changed
visualci review      # approve each change into the references
```

Status: live at https://visualci.com (the app is at https://app.visualci.com, the API at https://api.visualci.com and the MCP server at https://mcp.visualci.com/mcp), used by DocSpring. The design is in [docs/design.md](docs/design.md).

## Agent skills and plugin

`plugin/skills/` holds one agent skill for each CI provider and test tool, generated from the docs pages. `plugin/` is
a Claude Code and Cursor plugin with the skills and the MCP server, and the repository is its marketplace:

```sh
claude plugin marketplace add DocSpring/visualci
claude plugin install visualci@visualci
```

Or `npx skills add https://visualci.com`. See https://visualci.com/docs/skills/.

## Self-hosting

The server is written in [Laravel Rust](https://laravel.com/rust) and ships as one Docker image (`docker/app.Dockerfile`).
It needs Postgres, an S3-compatible bucket and a machine for the renderers. See https://visualci.com/docs/self-hosting/.

## License

Apache-2.0: see [LICENSE](LICENSE). The hosted service is available at https://visualci.com.
