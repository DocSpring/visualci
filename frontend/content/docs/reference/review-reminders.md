---
title: Review reminders
description: When a build's changes have waited 15 minutes for a review, VisualCI emails the people who can approve them and posts to your Slack channel, at most once in 24 hours per pull request.
---

Agents review most builds within minutes. When nobody has approved or rejected a build's changes 15 minutes after it
finished, VisualCI reminds the people who can: by email, and in a Slack channel if the project has one set.

## When a reminder is sent

A build gets a reminder when all of these are true:

- It finished with changes waiting for review (the same builds the `build.waiting` [webhook](/docs/reference/webhooks/)
  event is sent for), at least 15 minutes ago and no more than 3 days ago.
- It's still waiting: nobody approved, rejected or closed it, and VisualCI didn't approve it on its own (an unchanged
  build, or a suite's first).
- No newer build of the same suite on its branch replaced it, and none is still receiving or processing. A rerun that
  follows an earlier build doesn't get one of its own.
- It's a CI build. A local run waits only for the person who made it.
- It isn't a merge queue's build (a `gh-readonly-queue/…` branch). Its pull requests were reviewed already, and what
  it still waits for shows on them.
- Its project has review reminders on (the default).

Each pull request gets at most one reminder in any 24 hours, naming its newest waiting build. A build on a branch with
no pull request counts by its branch. If you push again after a reminder, the new build doesn't send another until 24
hours after it. A build that's still waiting then gets another reminder, for up to 3 days after it finished.

Builds that finished before reminders launched (11 December 2026) get none. On a server you run yourself, that's
when you upgraded to a version with reminders; `VISUALCI_REVIEW_REMINDERS_SINCE` sets another time.

VisualCI checks again that the build still waits just before it records the reminder, so a build approved in the
meantime gets none.

## Email

The reminder goes to every member with Member or Admin who can approve in the project: everyone except its
"can't approve" list, or only its approvers, as the project's [approver settings](/docs/reference/access/#who-can-approve)
say. People who approve only through a GitHub team aren't emailed. Read-only members aren't either.

Each person can turn these emails off on their **Account** page, under **Notifications**.

## Slack

VisualCI posts to Slack through an incoming webhook, which you make in Slack for one channel:

1. Go to [api.slack.com/apps](https://api.slack.com/apps), choose **Create New App**, then **From scratch**, and pick
   your workspace.
2. Under **Incoming Webhooks**, turn them on, choose **Add New Webhook to Workspace**, and pick the channel.
3. Copy the URL Slack shows. It starts with `https://hooks.slack.com/services/`.
4. On the project's **Settings** tab, under **Review reminders**, paste it into **Slack incoming webhook URL** and
   choose **Add Slack webhook** (admins). Or set `slack_webhook_url` with the MCP server's `update_project`, with a
   personal token: a project token can't set it.

Anyone who has the URL can post to the channel, so VisualCI stores it encrypted and shows only its last four
characters. An empty `slack_webhook_url` removes it. The message names the project, the pull request or branch, how
many changes wait, and has a button to the build. A post Slack doesn't accept is tried again 1, 5, 30 and 120 minutes
later, then marked failed. The settings show the last post and its result. A failed post never holds up the emails.

## Turning reminders off

An admin can turn reminders off for a project on its **Settings** tab, or with `update_project` and
`review_reminders: false`. That stops both the emails and the Slack posts. `get_project` shows `review_reminders` and,
when one is set, `slack_webhook` with the URL's last four characters and the last post.

## Self-hosting

The worker looks for builds due a reminder every five minutes, as it sends emails, and the emails heartbeat
(`VISUALCI_EMAILS_HEARTBEAT_URL`) fails when that look fails. Slack posts go out with the project webhook deliveries
and their heartbeat. Slack webhook URLs are encrypted with `APP_KEY`: after changing the key, each project sets its
URL again.
