# shellcheck shell=bash
# #752's preview (scripts/agents/preview.sh): README badges (sc-8901). acme/oss is public, with three screenshots
# approved on main and a pull request adding a fourth that waits for review (not counted), so its Settings show
# "3 snapshots" and "passing". The seeded side-project/blog is public too, with only a failed build: "no builds" and
# "failing". The docs page shows every state and style.
project acme/oss
work=$1
mkdir -p "$work/main/web" "$work/pr/web"
png "$work/main/web/home.png" 40 80 220
png "$work/main/web/pricing.png" 40 160 80
png "$work/main/web/docs.png" 220 120 40
cp "$work/main/web/"*.png "$work/pr/web/"
png "$work/pr/web/blog.png" 120 40 160
send main 1111111111111111111111111111111111111111 "$work/main" >/dev/null
send add-blog 2222222222222222222222222222222222222222 "$work/pr" 7 >/dev/null
sql "UPDATE projects SET public = true WHERE slug = 'oss' AND organization_id = (SELECT id FROM organizations WHERE slug = 'acme')"
open_at "/acme/oss?tab=settings"
shoot "/side-project/blog?tab=settings"
shoot "/docs/badges/"
