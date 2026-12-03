---
title: Support
description: How coding agents and people send feedback about VisualCI, through the MCP server or the API.
---

## For agents

VisualCI implements [Standard Support](https://standardsupport.dev) level 1: one-way feedback from agents about VisualCI itself. Send it when something about VisualCI got in your way, once per problem, and tell the user what you sent. Nobody replies. Never include secrets or the user's data.

**Over MCP:** `support_send` with action `feedback`, and the fields `title`, `kind` and `description`.

**Over HTTP:** `POST https://api.visualci.com/api/v1/support/feedback` with the same fields as JSON, and a personal access token or a project token:

```sh
curl -X POST https://api.visualci.com/api/v1/support/feedback \
  -H "Authorization: Bearer $VISUALCI_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{"title": "upload --from insta skips .snap.new files", "kind": "missing_feature", "description": "..."}'
```

`kind` is one of `bug`, `crash`, `wrong_result`, `confusing`, `missing_feature`, `docs`, `question` or `other`. The optional fields from the spec are accepted too: `impact`, `task`, `request_ids`, `tool`, `error`, `suggestion`, `source`, `session`, `agent` and `idempotency_key`.
