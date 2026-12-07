# shellcheck shell=bash
# sc-10697 part 2's preview (scripts/agents/preview.sh): snapshots marked unstable, by the CLI's runs and by a rerun of
# the same commit. Part 2 changes no screen: the marks show in get_build (`unstable`), saved to the scratch folder.
project acme/unstable-preview
# Set by preview.sh and `project`
url=${url:?} project_token=${project_token:?} project_name=${project_name:?}
work=$1
mkdir -p "$work/base/web" "$work/rerun1/web" "$work/rerun2/web" "$work/runs" "$work/out/web"
png "$work/base/web/clock.png" 40 80 220
png "$work/base/web/steady.png" 220 40 40
base=$(send main a000001 "$work/base")
approve "$base"

# A rerun of commit b000002 whose clock came out another colour: unstable in both builds (`rerun`)
png "$work/rerun1/web/clock.png" 40 180 60
png "$work/rerun1/web/steady.png" 220 40 40
png "$work/rerun2/web/clock.png" 230 200 40
png "$work/rerun2/web/steady.png" 220 40 40
first=$(send main b000002 "$work/rerun1")
second=$(send main b000002 "$work/rerun2")

# `visualci test --runs 2` whose clock differs between its two runs: unstable (`runs`)
png "$work/runs/clock-1.png" 120 40 200
png "$work/runs/clock-2.png" 40 200 200
cp "$work/base/web/steady.png" "$work/runs/steady.png"
echo 0 >"$work/runs/count"
export CI=true VISUALCI_API_URL=$url VISUALCI_TOKEN=$project_token VISUALCI_BRANCH=main VISUALCI_COMMIT=c000003
unset VISUALCI_PR VISUALCI_BASE_BRANCH VISUALCI_BUILD_ID
cli=$PWD/visualci
(cd "$work/runs" && "$cli" test --runs 2 --timeout 300 -- sh -c \
  'n=$(($(cat count) + 1)); echo $n >count; mkdir -p out/web; cp clock-$n.png out/web/clock.png; cp steady.png out/web/steady.png; "$0" upload out' \
  "$cli" >"$work/runs.log" 2>&1) || true
runs=$(grep -o 'builds/[0-9]*' "$work/runs.log" | tail -1 | cut -d/ -f2)

for n in "$first" "$second" "$runs"; do
  mcp get_build "{\"project\":\"$project_name\",\"build\":\"$n\"}" >"$work/get_build-$n.json" || true
done
echo "main #$base (baseline); rerun of b000002: #$first and #$second (web/clock unstable: rerun in both); test --runs 2: #$runs (web/clock unstable: runs)"
echo "get_build answers: $work/get_build-*.json; the CLI's output: $work/runs.log"
open_at "/acme/unstable-preview/builds/$second"
