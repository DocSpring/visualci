# shellcheck shell=bash
# #390's preview (scripts/agents/preview.sh): a snapshot that goes A -> B on main and back to A in a pull request,
# so its row says "Same as build #N (a revert?)", beside a snapshot whose change is new.
project acme/same-as-preview
work=$1
mkdir -p "$work/a/web" "$work/b/web" "$work/pr/web"
png "$work/a/web/switch.png" 220 40 40
png "$work/a/web/other.png" 40 80 220
png "$work/b/web/switch.png" 40 180 60
png "$work/b/web/other.png" 40 80 220
png "$work/pr/web/switch.png" 220 40 40
png "$work/pr/web/other.png" 230 200 40

first=$(send main a000001 "$work/a")
approve "$first" || true
second=$(send main b000002 "$work/b")
approve "$second"
pr=$(send revert-switch c000003 "$work/pr" 7)
echo "main #$first (red), main #$second (green), pull request #$pr (red again): build #$pr should say \"Same as build #$first\" on web/switch"
open_at "/acme/same-as-preview/builds/$pr"
