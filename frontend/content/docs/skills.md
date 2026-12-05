---
title: Skills and plugin
description: Install VisualCI's agent skills, one for each CI provider and test tool, and the plugin that adds them with the MCP server.
---

VisualCI's [agent skills](https://agentskills.io/) tell a coding agent how to set VisualCI up and review its builds. Each skill is one docs page: `visualci` sets VisualCI up and picks the others, `visualci-review` reviews a build over MCP, and there's one for each CI provider and test tool, from `visualci-github-actions` to `visualci-playwright`. The source is in [the repository](https://github.com/DocSpring/visualci/tree/main/plugin/skills).

## The plugin

The plugin adds the skills and the [MCP server](/docs/agents/) in one step. It's the same plugin for Claude Code, Gemini CLI and Cursor: Markdown, JSON and a logo, in [plugin/](https://github.com/DocSpring/visualci/tree/main/plugin), so it runs no code on your machine.

### Claude Code

```sh
claude plugin marketplace add DocSpring/visualci
claude plugin install visualci@visualci
```

Then select `visualci` in `/mcp` to sign in.

### Gemini CLI

```sh
gemini extensions install https://github.com/DocSpring/visualci
```

Then run `/mcp auth visualci` in Gemini CLI to sign in. `gemini extensions update visualci` gets new versions.

### Cursor

A team admin imports `https://github.com/DocSpring/visualci` as a team marketplace (Dashboard, **Settings**, **Plugins**, **Team Marketplaces**, **Import**). Then anyone on the team installs VisualCI from the marketplace panel and signs in to the `visualci` MCP server in Cursor's settings.

## Only the skills

The [skills CLI](https://github.com/vercel-labs/skills) installs them into Cursor, Windsurf, OpenCode and other agents without the plugin:

```sh
npx skills add https://visualci.com
```

`npx skills add DocSpring/visualci` installs the same skills from GitHub. Then [connect the MCP server](/docs/agents/). Run `npx skills update` to get new versions.

## From the MCP server

An agent connected to the MCP server reads the skills with `get_skill`: without a name it lists them, with one it returns that skill.
