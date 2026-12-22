#!/usr/bin/env bash
# CI's security job, and `mise run ci:security`: the workflows (actionlint, zizmor), spelling (typos), JS/TS (oxlint),
# shell scripts (ShellCheck), source files' length, lint suppressions, duplicated code (jscpd, a ratchet), the copy
# people read (banned phrases and a length budget), the Dockerfiles (hadolint), the merge script's and the PDF
# allowlist's tests, main's required checks against ci.yml's jobs, PDFs not on .pdf-allowlist, get_skill's goldens
# against plugin/skills (no Rust build), crates released in step at one version in Cargo.lock, and secrets (Betterleaks)
# in the commits since the base (scripts/ci/checks.sh: CI's BASE, else where this branch left origin/main). mise.toml
# pins the tools.
#
# zizmor's online audits (impostor commits, actions with known vulnerabilities) run only with ZIZMOR_ONLINE=1, which CI
# sets on pull requests: a new advisory against a pinned action shouldn't turn main red, which holds back the CLI
# release (release.yml waits for a green CI on main) with no code change. They need GH_TOKEN, and are tried up to
# three times when GitHub's API can't be reached (scripts/ci/zizmor_online.sh).
set -uo pipefail
cd "$(git rev-parse --show-toplevel)" || exit 1
# shellcheck source=scripts/ci/checks.sh
. scripts/ci/checks.sh
base=$(base_commit)

check actionlint actionlint
check typos typos
check oxlint oxlint --deny-warnings .
check shellcheck scripts/ci/shellcheck.sh
check file-length scripts/ci/check_file_length.py
check suppressions scripts/ci/check_suppressions.py
check hadolint hadolint docker/app.Dockerfile docker/renderer.Dockerfile
check merge-pr-tests python3 -m unittest scripts/agents/test_merge_pr.py
check main-conflicts-tests python3 -m unittest scripts/agents/test_main_conflicts.py
check pdf-allowlist-tests python3 -m unittest scripts/ci/test_pdf_allowlist.py
check test-services-tests python3 -m unittest scripts/dev/test_test_services.py
check on-dev-tests python3 -m unittest scripts/dev/test_on_dev.py
check unused-exports-tests python3 -m unittest scripts/ci/test_unused_exports.py
check cli-version-tests python3 -m unittest scripts/ci/test_cli_version.py
check lockstep scripts/ci/check_lockstep.py
check lockstep-tests python3 -m unittest scripts/ci/test_check_lockstep.py
check action-fork-tests python3 -m unittest scripts/ci/test_action_fork.py
check action-cancelled-tests python3 -m unittest scripts/ci/test_action_cancelled.py
check install-sh-tests python3 -m unittest scripts/ci/test_install_sh.py
check orb-bump-tests python3 -m unittest scripts/release/test_orb_bump.py
check duplication scripts/ci/check_duplication.py
check copy scripts/ci/check_copy.py
check copy-tests python3 -m unittest scripts/ci/test_check_copy.py
check doc-versions scripts/ci/check_doc_versions.py "$base"
check doc-versions-tests python3 -m unittest scripts/ci/test_check_doc_versions.py
check zizmor-online-tests python3 -m unittest scripts/ci/test_zizmor_online.py
check wrangler-deploy-tests python3 -m unittest scripts/ci/test_wrangler_deploy.py
check links-live-tests python3 -m unittest scripts/ci/test_links_live.py
check apt-archive-tests python3 -m unittest scripts/ci/test_apt_ubuntu_archive.py
check design-review-tests python3 -m unittest scripts/ci/test_design_review.py
check md-width scripts/ci/check_md_width.py
check npm-publish scripts/ci/check_npm_publish.py
check npm-publish-tests python3 -m unittest scripts/ci/test_check_npm_publish.py
check md-width-tests python3 -m unittest scripts/ci/test_check_md_width.py
check duplication-tests python3 -m unittest scripts/ci/test_duplication.py
check required-checks-tests python3 -m unittest scripts/ci/test_required_checks.py
check image-digest-tests python3 -m unittest scripts/ci/test_image_digest.py
check unpack-visual-tests python3 -m unittest scripts/ci/test_unpack_visual.py
check wait-artifact-tests python3 -m unittest scripts/ci/test_wait_artifact.py
check skills-golden scripts/ci/check_skills_golden.py
check skills-golden-tests python3 -m unittest scripts/ci/test_check_skills_golden.py
# Main's ruleset requires every job that runs on pull requests (it reads the rules with GH_TOKEN)
if [ -n "$base" ]; then
  check required-checks scripts/ci/check_required_checks.py --base "$base"
else
  check required-checks scripts/ci/check_required_checks.py
fi
# Every PDF in the repository, and every PDF any commit since the base adds (even one a later commit deletes), is on
# .pdf-allowlist with its bytes: the repository is public (sc-10019).
if [ -n "$base" ]; then
  check pdf-allowlist python3 scripts/ci/pdf_allowlist.py --commits "$base"
else
  check pdf-allowlist python3 scripts/ci/pdf_allowlist.py
fi
if [ "${ZIZMOR_ONLINE-}" = 1 ]; then
  check zizmor scripts/ci/zizmor_online.sh --no-progress .
else
  check zizmor zizmor --no-progress --offline .
fi
# The commits since the base; with none to compare with (a new branch, a manual run), the files as they are. Old
# history isn't scanned: what's there is made-up test values in code since deleted.
if [ -n "$base" ]; then
  check betterleaks betterleaks git --no-banner --config .betterleaks.toml --log-opts="$base..HEAD" .
else
  check betterleaks betterleaks dir --no-banner --config .betterleaks.toml .
fi
checks_done
