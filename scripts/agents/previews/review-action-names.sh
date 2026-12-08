# shellcheck shell=bash
# sc-11296's preview (scripts/agents/preview.sh): a pull request build with one changed page, so its snapshot page shows
# the two page actions, "Also accept this" and "Always ignore this diff", with the (?) beside them.
project acme/page-actions
work=$1
mkdir -p "$work/main/web" "$work/pr/web"
png "$work/main/web/home.png" 40 80 220 1200 1600
png "$work/pr/web/home.png" 40 160 120 1200 1600
base=$(send main a000001 "$work/main")
approve "$base" || true
pr=$(send new-colours b000002 "$work/pr" 9)
echo "main #$base, pull request #$pr: web/home changed"
open_at "/acme/page-actions/builds/$pr"
