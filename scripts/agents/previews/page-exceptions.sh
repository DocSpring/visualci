# shellcheck shell=bash
# sc-11441's preview (scripts/agents/preview.sh): a pull request build whose web/home page is also accepted and whose
# web/pricing diff is always ignored, so the project's settings list both under "Also accepted and ignored".
project acme/page-exceptions
work=$1
mkdir -p "$work/main/web" "$work/pr/web"
png "$work/main/web/home.png" 40 80 220 1200 1600
png "$work/main/web/pricing.png" 230 200 40 1200 1600
png "$work/pr/web/home.png" 40 160 120 1200 1600
png "$work/pr/web/pricing.png" 220 40 40 1200 1600
base=$(send main a000001 "$work/main")
approve "$base" || true
pr=$(send new-colours b000002 "$work/pr" 9)
mcp review_page "{\"project\":\"acme/page-exceptions\",\"build\":$pr,\"name\":\"web/home\",\"position\":0,\"action\":\"variant\"}" >/dev/null
mcp review_page "{\"project\":\"acme/page-exceptions\",\"build\":$pr,\"name\":\"web/pricing\",\"position\":0,\"action\":\"ignore\"}" >/dev/null
echo "pull request #$pr: web/home also accepted, web/pricing ignored"
open_at "/acme/page-exceptions?tab=settings"
