---
title: Webhooks
description: VisualCI posts a project's build events to a URL you choose, signed with your secret, so your own tools hear when a build waits for review or has finished, without polling.
---

A project can post its builds' events to one URL. Set it on the project's **Settings** tab under **Webhook** (admins),
or with the MCP server's `update_project` (`webhook_url` and `webhook_secret`). The URL must start with `https://`
and reach a public address. The secret is at least 16 characters. It's stored encrypted and never shown again, so keep
your own copy. An empty URL removes the webhook and its secret.

## Events

| Event | Sent when |
| --- | --- |
| `build.waiting` | A build finished with changes waiting for review. Sent again if its pull request is closed and reopened. |
| `build.completed` | A build finished or failed (timed out, out of credits), and again each time its review state changes: approved, rejected, closed, approved again. |

A build that waits for review sends both, `build.completed` first. To have people reminded by email and in Slack when
a build has waited 15 minutes, see [Review reminders](/docs/reference/review-reminders/).

## Payload

Each delivery is a `POST` with a JSON body:

```json
{
  "event": "build.waiting",
  "at": "2026-12-08T17:22:32.494917Z",
  "project": "acme/web",
  "build": {
    "number": 128,
    "name": "default",
    "branch": "checkout-button",
    "commit": "4f9c2e1a7b3d5f6e8091a2b3c4d5e6f708192a3b",
    "pr_number": 42,
    "queued_pr": null,
    "mode": "ci",
    "state": "completed",
    "conclusion": "changes",
    "review_state": "pending",
    "url": "https://app.visualci.com/acme/web/builds/128"
  }
}
```

- `at` is when the event happened. A retry can arrive after a later event, so order events by `at`.
- `state` is `completed` or `failed`. `conclusion` is `unchanged`, `changes` or `failed`, or `null` for a build that
  failed before it finished.
- `review_state` is `pending`, `approved`, `rejected` or `closed`.
- `queued_pr` is the pull request a merge queue build is for, or `null` when it isn't a merge queue build.

## Headers

| Header | Value |
| --- | --- |
| `X-VisualCI-Event` | The event, as in the body. |
| `X-VisualCI-Delivery` | The delivery's id. Retries keep the same id, so you can use it to skip duplicates. |
| `X-VisualCI-Signature-256` | `sha256=` and the hex HMAC-SHA256 of the raw body, keyed with your secret. |
| `User-Agent` | `VisualCI-Webhook/1` |

## Checking the signature

Compute the HMAC of the raw body before parsing it, and compare it in constant time. This is the same scheme GitHub
uses, so a GitHub webhook verifier works too. In Node:

```js
import { createHmac, timingSafeEqual } from 'node:crypto'

// rawBody: the request body as a Buffer, before JSON parsing
export function verified(rawBody, header, secret) {
  const expected = Buffer.from('sha256=' + createHmac('sha256', secret).update(rawBody).digest('hex'))
  const given = Buffer.from(header ?? '')
  return given.length === expected.length && timingSafeEqual(given, expected)
}
```

In Python:

```python
import hashlib, hmac

def verified(raw_body: bytes, header: str, secret: str) -> bool:
    expected = "sha256=" + hmac.new(secret.encode(), raw_body, hashlib.sha256).hexdigest()
    return hmac.compare_digest(expected, header or "")
```

Answer with any 2xx status within 10 seconds. VisualCI reads nothing else from the response and doesn't follow
redirects.

## Retries

A delivery that doesn't get a 2xx answer (another status, a timeout, a connection error) is tried again 1, 5, 30 and
120 minutes later: five attempts in all, then it's marked failed. The project's **Settings** tab shows the last
delivery and its result. A webhook removed while deliveries are waiting cancels them.

## Self-hosting

The worker sends deliveries as soon as they're queued, and again every minute. Set
`VISUALCI_PROJECT_WEBHOOKS_HEARTBEAT_URL` (with `VISUALCI_PROJECT_WEBHOOKS_HEARTBEAT_TOKEN`) to a heartbeat
monitor. It fails when a delivery has been due for 30 minutes without being tried, which means the job isn't running.
A team's endpoint being down never fails it. Webhook secrets are encrypted with `APP_KEY`: after changing the key,
each project sets its secret again. Finished deliveries are deleted after 30 days, except each project's last. See the
[environment variables](/docs/self-hosting/environment-variables/).
