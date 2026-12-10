# shellcheck shell=bash
# A fork pull request's unchanged build waiting for review (scripts/agents/preview.sh, sc-12111). Its images match
# the baseline, but it came from a fork, so a person approves it: the build page offers Approve all. The build is sent
# as an ordinary pull request build, then marked as a fork's, as POST /api/v1/builds/fork makes it.
project acme/fork-preview
work=$1
mkdir -p "$work/base/web"
png "$work/base/web/home.png" 40 80 220 400 240
png "$work/base/web/pricing.png" 30 160 90 400 240

baseline=$(send main a000001 "$work/base")
approve "$baseline" || true
fork=$(send someone:fix-typo b000002 "$work/base" 12)
sql "UPDATE builds b SET from_fork = true, review_state = 'pending', branch = 'someone:fix-typo',
    warnings = '[\"Fork pull request: the base branch''s settings apply, and this pull request''s visualci.yml was set aside\"]'::jsonb
  FROM projects p JOIN organizations o ON o.id = p.organization_id
  WHERE b.project_id = p.id AND o.slug = 'acme' AND p.slug = 'fork-preview' AND b.number = $fork"
echo "acme/fork-preview build #$fork: from a fork, unchanged, waiting for review"
open_at "/acme/fork-preview/builds/$fork"
