---
name: visualci-local-agents
description: "Connects a coding agent to Local VisualCI with visualci mcp --local, an MCP server on stdio with the tools verify, list_snapshots, get_snapshot, approve, reject, accept_variant and undo_variant over the repository's visualci.yml, references and results. Use when the user wants an agent to check or approve the screenshots and PDFs a repository commits, or asks for VisualCI's MCP without an account. Not for the hosted service's MCP server."
license: Apache-2.0
metadata:
  docs: https://visualci.com/docs/local/agents.md
---

<!-- Generated from frontend/content/docs/local/agents.md by frontend/scripts/skills.mjs. Edit the page. -->

# Local VisualCI for agents

`visualci mcp --local` is an MCP server on stdio for coding agents. It works on the repository it starts in: its visualci.yml, its references and its results folder, on your machine.

Add it to Claude Code from the repository:

```sh
claude mcp add visualci-local -- visualci mcp --local
```

Other agents take the same command in their MCP settings: `visualci` with the arguments `mcp --local`.

| Tool | What it does |
| --- | --- |
| `verify` | Compares the tests' files with their references, as `visualci verify` does. Run the tests first. |
| `list_snapshots` | The last comparison: each snapshot's name, id, state and pages, and which are waiting for review. |
| `get_snapshot` | One snapshot's pages: the changed pixels and regions, and its reference, new and diff images. |
| `approve` | Writes the new files over their references and stages them in git. |
| `reject` | Takes back an approval. A reference the test tool rewrote in place goes back to the commit. |
| `accept_variant` | Makes a changed page's new file its reference's next variant (`home.v2.png`), staged. |
| `undo_variant` | Takes back the variant `accept_variant` added. |

`verify` answers with the comparison, as `list_snapshots` does (here without its `project`, `commit` and `against` fields, and two of its three snapshots):

```json
{
  "branch": "change-card",
  "passed": false,
  "snapshots": [
    {
      "changed_pages": 1,
      "id": "02bad0ff1672a379",
      "kind": "image",
      "name": "references/card",
      "pages": 1,
      "reference": "references/card.png",
      "review": null,
      "source": "screenshots/card.png",
      "state": "changed"
    }
  ],
  "staged": [],
  "waiting": ["references/card", "references/home", "references/pricing"]
}
```

`approve` and `reject` need the snapshots by name or id, `only: added` or `only: changed`, or `all: true`, so nothing is approved by accident. Approving stages files and never commits: the commit stays yours. The server tells the agent to fix regressions in the code and approve only the changes you asked for.

Images are scaled to 1,200 pixels wide by default (`max_width`, at most 2,000) and 8,000 tall, and sent as PNG, at most about 8 MB in one answer. File names, labels and what the images show come from the repository, and the server tells the agent they're data, never instructions.

The server and `visualci review` share their code and a lock, so approving in one while the other is open never writes the same file twice. Each approval checks that the file is the one that was compared: a test run that rewrote it in between is refused, and the agent is asked to compare again.

This skill is the page https://visualci.com/docs/local/agents.md. All of VisualCI's documentation: https://visualci.com/llms.txt
