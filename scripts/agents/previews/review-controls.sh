# shellcheck shell=bash
# sc-11140's preview (scripts/agents/preview.sh): a pull request build with two changed screenshots, to click "Add
# note", "Comment" and "Download images" on and watch that nothing else in their rows moves.
project acme/review-controls
work=$1
mkdir -p "$work/main/web" "$work/pr/web"
png "$work/main/web/home.png" 40 80 220 1200 1600
png "$work/main/web/pricing.png" 230 200 40 1200 1600
png "$work/pr/web/home.png" 40 160 120 1200 1600
png "$work/pr/web/pricing.png" 220 40 40 1200 1600
base=$(send main a000001 "$work/main")
approve "$base" || true
changed=$(send review-controls b000002 "$work/pr" 9)
echo "main #$base; pull request #$changed changes web/home and web/pricing"
open_at "/acme/review-controls/builds/$changed"
