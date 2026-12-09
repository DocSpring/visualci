# shellcheck shell=bash
# The unchanged snapshot page's preview (scripts/agents/preview.sh). The seeded web project's build 5, on main, is the
# same as its baseline: every snapshot in it is unchanged (images, a PDF, text, JSON and HTML), so its pages show only
# the content. Beside it, a branch whose second build puts back the baseline's image after its first changed it: that
# snapshot is unchanged against the baseline, and "Compared with: Previous build" makes it a change, with the views of
# a change and the highlight back.
project acme/unchanged-preview
work=$1
mkdir -p "$work/base/web" "$work/changed/web" "$work/back/web"
png "$work/base/web/button.png" 40 80 220 400 240
png "$work/changed/web/button.png" 40 180 60 400 240
png "$work/back/web/button.png" 40 80 220 400 240

baseline=$(send main a000001 "$work/base")
approve "$baseline" || true
changed=$(send button-colour b000002 "$work/changed" 8)
back=$(send button-colour c000003 "$work/back" 8)
echo "web build 5: every snapshot unchanged. acme/unchanged-preview build #$back: web/button unchanged against the baseline, changed against build #$changed"
open_at /acme/web/builds/5
