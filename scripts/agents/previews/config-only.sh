# shellcheck shell=bash
# shellcheck disable=SC2154 # url and project_token come from preview.sh, which sources this script
# #462's preview (scripts/agents/preview.sh): a pull request whose first push changes two screenshots a little (waiting
# for review), then whose second push changes only visualci.yml, a threshold that tolerates them, so CI skips the tests
# and finishes the build empty. That build shows visualci.yml to review and both screenshots compared under the new
# threshold (unchanged now), rather than the first push's result.
project acme/config-only-preview
work=$1
mkdir -p "$work/main/web" "$work/pr/web"
png "$work/main/web/signature-modal-draw.png" 220 40 40
png "$work/main/web/signature-modal-type.png" 40 80 220
png "$work/main/web/dashboard.png" 40 160 80
png "$work/pr/web/signature-modal-draw.png" 214 40 40
png "$work/pr/web/signature-modal-type.png" 40 80 214
png "$work/pr/web/dashboard.png" 40 160 80
printf 'threshold:\n  "**": 0\n  "web/signature-modal-*": 0.1\n' >"$work/visualci.yml"

# skip <branch> <commit> <pr>: a CI run that skipped the tests, its inputs unchanged, with the work folder's
# visualci.yml; prints the build's number.
skip() {
  local id
  export CI=true VISUALCI_API_URL=$url VISUALCI_TOKEN=$project_token VISUALCI_BRANCH=$1 VISUALCI_COMMIT=$2
  export VISUALCI_PR=$3 VISUALCI_BASE_BRANCH=main
  id=$(VISUALCI_CONFIG=$work/visualci.yml ./visualci build create --subset 2>/dev/null)
  VISUALCI_BUILD_ID=$id VISUALCI_CONFIG=$work/visualci.yml ./visualci build finalize --empty-reason "inputs unchanged" \
    --wait --timeout 300 >/dev/null 2>&1 || true
  curl -fsS -H "authorization: Bearer $project_token" "$url/api/v1/builds/$id" |
    python3 -I -c 'import json,sys; print(json.load(sys.stdin)["number"])'
}

first=$(send main a000001 "$work/main")
approve "$first" || true
changed=$(send signature-threshold b000002 "$work/pr" 7)
config=$(skip signature-threshold c000003 7)
echo "main #$first; pull request #$changed changes the two signature modals a little; #$config changes only visualci.yml and shows the file and both modals under its threshold"
open_at "/acme/config-only-preview/builds/$config"
