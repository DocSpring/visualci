# VisualCI plugin

[VisualCI](https://visualci.com) compares the PDFs, screenshots, JSON, HTML and text files a test suite produces with
approved baselines, and shows what changed for a person or an agent to review.

This plugin gives your agent:

- **The VisualCI MCP server** (`https://mcp.visualci.com/mcp`, Streamable HTTP). Sign in once with OAuth in the
  browser. Your agent lists builds, shows what changed and approves or rejects it.
- **Agent skills** for setting VisualCI up in each CI provider and test tool, reviewing builds, running comparisons
  locally and writing `visualci.yml`. Start with the `visualci` skill. Each skill is generated from a page of the
  [docs](https://visualci.com/docs/).

The plugin is Markdown, JSON and a logo. It runs no code on your machine.

## Install

Claude Code:

```sh
claude plugin marketplace add DocSpring/visualci
claude plugin install visualci@visualci
```

Cursor: import `DocSpring/visualci` as a team marketplace. See [Agent skills](https://visualci.com/docs/skills/) for
every agent.

## The VisualCI CLI: a one-time setup you start

Uploading snapshots needs the `visualci` CLI. The skills never install it without asking you. You install it once, when you
choose to, on your own machine:

```sh
curl -fsSL https://visualci.com/install.sh | sh
```

The script's source is
[frontend/public/install.sh](https://github.com/DocSpring/visualci/blob/main/frontend/public/install.sh) in this
repository. Read it before you run it. It downloads the latest
[GitHub release](https://github.com/DocSpring/visualci/releases) for your platform, checks its SHA-256 and installs
the binary. Set `VISUALCI_VERSION` and `VISUALCI_SHA256` to install one release and refuse anything else.

In CI, the skills use VisualCI's GitHub Action, which downloads the CLI release it's pinned to and checks its
attestation (`gh attestation verify`: built by DocSpring/visualci's release workflow), or download a pinned release
tarball and check it against its pinned SHA-256 with `sha256sum -c`. The CircleCI orb, once published, checks each
download against the SHA-256 pinned in it. Either way you review those lines in the pull request that adds them.

## Feedback

The MCP server's `support_send` tool sends feedback or a support request to VisualCI. The skills name it, but none of
them tells your agent to send anything without asking you.

## License

Apache-2.0.
