# VisualCI

Visual regression testing for documents first (PDFs and their pages), plus browser and mobile screenshots. The
design is in `docs/design.md`; read it before changing the architecture, and update it in the same change when you do.

## Rules

- **Never push to `main`; every change goes through a pull request.** A ruleset on `main` requires the CI jobs and
  the **VisualCI** check, which stays pending until the PR's VisualCI build is reviewed. Before you merge:
  1. Wait for CI. Then review the PR's build over VisualCI's MCP server (`list_builds` for the branch, `get_build`,
     `get_snapshot`; `contact_sheet` for many screenshots), the way our customers' agents do.
  2. Approve changes the PR meant to make (`review`). Fix the code and push again for anything it didn't mean: a
     page that looks broken is a regression even when CI is green.
  3. Put it in the merge queue (below) once every check is green and another agent has reviewed the code. If the
     queue stalls on a VisualCI build waiting for review, that's a review nobody made. Never bypass the ruleset.
  (1 Dec 2026, unreviewed builds let a CSS break from three merges reach production.)
- **Git hooks format your commits: install them once per clone** with `mise install && lefthook install` (the hooks
  live in the clone's shared `.git/hooks`, so its worktrees all get them; `lefthook.yml` lists them). The pre-commit
  hook runs the formatters on the staged files and stages what they change. CI has no format check (Nathan, 5 Dec
  2026, sc-9611), so a commit made without the hooks lands unformatted: never commit with `--no-verify`.
- **Run CI's checks before you push** with mise: `mise run ci:quick` (security, migrations, orb, cli-version, the
  frontend's types, tests and unused exports, and lint: CI's clippy over every target, tests included, with warnings as
  errors; the frontend has `pnpm typecheck`, `pnpm lint` and `pnpm test` of its own) or `mise run ci` (those and test).
  Lint and test compile Rust: they go to the build machine through scripts/on-dev, holding a build slot, never on the
  box you're on; on a machine with Rust and no build host to reach, `VISUALCI_BUILD_HERE=1` runs them where you are. A
  failing task stops the others: `mise run -c ci:quick` lets them all finish. `scripts/on-dev fix` isn't lint: clippy's
  `--fix` leaves what it can't fix (an unused variable) and passes. Each task calls the script its CI job calls
  (`scripts/ci/security.sh`, `lint.sh`, `migrations.sh`), against where your branch left origin/main, so change a check
  in that script, not in ci.yml alone.
- **Copy build results back right away** with `scripts/on-dev pull <path>...` (regenerated goldens, screenshots, a
  report): it fetches them from the box the last command used, and the next command's sync would put your copy back
  over them.
- **A push that conflicts with main warns you** (the pre-push hook, `scripts/agents/main-conflicts.sh`): GitHub runs no
  CI on a pull request that conflicts with main, so nothing reports until you rebase.
- **Test what you push:** commit, check `git status --porcelain` is empty, run the tests on that tree, and push that
  HEAD. Undo an experiment by copying the file aside and back: `git checkout <file>` restores the index, dropping your
  unstaged edits with it (9 Dec 2026, #675 was pushed without the line its tests had passed with).
- **Workflows, secrets, spelling, JS/TS and shell scripts are checked** by CI's `security` job and the pre-commit
  hook: actionlint, zizmor, Betterleaks, typos (`_typos.toml`), oxlint (`.oxlintrc.json`) and ShellCheck
  (`scripts/ci/shellcheck.sh`); mise.toml pins them. The typos hook only checks (it never rewrites what you
  tested): fix what it names, or run `mise run fix-typos`. Keep a misspelling a test needs on purpose with a
  `spellchecker:disable-line` comment as the very last thing on its line (`# ...` or `// ...`, the reason before it);
  for a word used in many places, or a file without `#` or `//` comments (Markdown, CSS, HTML), an `extend-ignore-re`
  entry in `_typos.toml` with the reason. Encode test bytes in the test (`STANDARD.encode(b"…")`) rather than pasting
  base64, which typos reads as words.
- **Source files stay under 500 lines** (1,000 for tests and migrations; `scripts/ci/check_file_length.py`). The files
  that were already longer have their own caps in `scripts/ci/file_lengths.txt`: split one rather than grow it past its
  cap, never raise a cap, lower one whose file shrank, and delete its line once it's under the limit (the pre-commit
  hook fails on a file you touch until you do; CI only prints a notice, since the merge queue tests shrinking pull
  requests together). **Every lint suppression** (`#[allow(...)]`,
  `@ts-expect-error`, `# noqa`, a zizmor ignore and the rest) is listed in `scripts/ci/suppressions.txt` with its
  reason, added in the change that adds it (`scripts/ci/check_suppressions.py`). Fix what a lint finds before you
  reach for a suppression.
- **Unused code fails CI:** cargo-shear fails on unused Rust dependencies in the three workspaces (`lint` job; its
  unlinked-file warnings don't fail), and Knip on unused files and dependencies in `frontend/` and `scripts/screenshots`
  (one run from the root's `knip.jsonc`, so each sees the other's imports), and in the gallery's workspace
  (`clients/gallery`) and `scripts/brand` (each one's `knip.jsonc`, `clients` job). Unused exports only go down
  (`scripts/ci/unused_exports.txt`).
  Delete what they find; ignore something only in their config, with the reason beside it.
- **Coverage has a floor.** CI's test and app jobs run the tests under cargo-llvm-cov (`scripts/ci/coverage.sh`), and a
  suite whose share of lines run falls below its floor fails. Floors only go up: raise one with a change that lifts its
  suite a point or more past it, and test the code a change adds rather than lower one. `mise run ci:test` runs the
  crates' on the build machine. For app/'s, name the test database as for app/'s tests (below):
  `scripts/on-dev run env VISUALCI_APP_TEST_DATABASE_URL=postgres://...@127.0.0.1:55433/visualci_app_test_<story>
  scripts/ci/coverage.sh app`.
- **Links are checked** by lychee (`lychee.toml`): CI's `clients` job checks every page, file and `#anchor` the built
  site links to, offline, so a broken internal link fails the build that makes it. The Audit workflow checks every link
  on the live site, outside ones included, each night. Exclude a link in `lychee.toml` only with the reason beside it.
- **CLI releases carry build provenance**: release.yml's attest job attests every archive in one call, tried three
  times (`actions/attest`), so `gh attestation verify visualci-<target>.tar.gz -R DocSpring/visualci`
  proves a download was built by this repo's release workflow. The commit it names is main's tip when the release
  started, which can be later than the commit built if someone pushed meanwhile. Keep the attestation step when changing how the
  archives are built or named. Allow a word or turn a lint rule off for a file only in those
  files, with the reason beside it. Pin every action by commit SHA with its version in a comment (`pinact run` does
  it). Ignore a zizmor finding only inline (`# zizmor: ignore[audit]`) with the reason beside it; allow a made-up
  value in `.betterleaks.toml` only with a description of what it is. A real secret that reached a commit is revoked,
  not allowlisted.
- **No OpenAPI spec, so no OpenAPI lint.** The CI API is documented in `frontend/content/docs/reference/api.md` and
  pinned by the golden API tests (`app/tests/golden/api`); customers and agents use the CLI and the MCP server.
- **Dependencies are audited** by the Audit workflow (on pull requests and daily on main): cargo-deny for the Rust
  workspaces (a `deny.toml` beside each manifest: advisories, licences, sources) and Trivy for every lockfile. Fix a
  finding by upgrading. An ignore says why it doesn't apply: in `deny.toml` with a `reason`, in `.trivyignore.yaml`
  with a `statement` and an `expired_at` at most six months out. A new dependency licence goes into `deny.toml`'s
  allow list only after a look (no copyleft in the CLI or the images). In `deny.toml`, ignores and licences nothing
  uses any more fail the job: remove them.
- **Images are linted and scanned.** hadolint checks the Dockerfiles (`.hadolint.yaml`), and Trivy scans the built
  images in CI's images job: fixable HIGH/CRITICAL vulnerabilities and forbidden licences fail a pull request (the
  renderer's only when the pull request rebuilds it; on main they only report, and the Audit workflow scans the live app
  and renderer images daily). The Dockerfiles' `FROM` lines pin each base image as `<image>:<tag>@<digest>`, the
  multi-platform index's digest (so local builds on arm64 still work), and that's the only place its version is
  written. CI builds from the image's linux/amd64 copy in the mirror (`scripts/ci/base_images.sh` writes the
  `build-contexts`; `mirror.yml` copies each FROM image once it reaches main, and until then CI builds from Docker Hub at
  the same digest, with a warning). The app's runtime stage takes Debian's security updates on every build. The
  renderer doesn't: its packages (fonts, MuPDF, Java and their libraries, and the base image's own packages, which it
  upgrades) come from snapshot.debian.org at `DEBIAN_SNAPSHOT` in `docker/renderer.Dockerfile`, so a rebuild installs
  the same versions and can't move pixels by itself (sc-10019). Moving that date, or editing anything that changes how a
  page is drawn (`docker/renderer/`, PDFBox's version), means a `docker/renderer.version` bump, which redraws every
  customer's PDFs (their bases too): compare the old and new images' PNGs byte for byte on real PDFs first. CI's
  images job also draws the renderer fixtures' pages at 140 DPI with the commit's renderer image
  (`scripts/ci/renderer-fixtures.sh`) and sends them as the `renderer` build: review its changes like any other
  build's, since each one is a pixel that moves for customers.
- **Merge through the merge queue: `gh pr merge <pr> --auto --squash`**, once CI is green, the PR's VisualCI builds
  are reviewed and another agent has reviewed the code (Nathan, 8 Dec 2026: one PR at a time under a lock was too
  slow). The queue, a ruleset on `main`, tests groups of up to 20 queued PRs together on a
  `gh-readonly-queue/main/pr-N-…` branch and merges each group whose newest entry is green. A PR needn't be up to date
  with `main` to join it. `gh` answers only "The merge strategy for main is set by the merge queue": that isn't a
  failure, the PR is queued or will be once its checks pass. Check with `gh pr view <pr> --json
  autoMergeRequest,mergeStateStatus` (`DIRTY` means it conflicts with `main`: rebase it) or the queue itself. What it
  can't do for you:
  - A group's VisualCI build carries the approvals its PRs' builds made (`domain::merge_queue`), so only a change no
    queued PR approved as it is (two that change the same screenshot) waits for review, and it holds the queue: review
    it at once (VisualCI's MCP: `list_builds` with `waiting_for_review`, or `whoami`).
  - A PR that conflicts with the group, or fails in it, leaves the queue: rebase or fix it, push, and queue it again.
    Pushing to a queued PR's branch takes it out of the queue too.
  - No `gh pr merge --delete-branch`. The repository deletes a merged branch itself, and GitHub then moves a PR
    stacked on it onto `main`; a branch the client deletes closes that PR instead (5 Dec 2026, #259 closed when #257
    merged). `scripts/agents/merge-pr.sh` (one merge at a time under Fleetlayer's main-merge lock) came before the
    queue: don't use it.
- **A PR that fixes a feedback report names its id** in the description ("Fixes feedback 44"). Reports are what
  customers' agents send with `support_send` (read them with the admin MCP's `list_feedback` and `get_feedback`). Once
  the PR merges, its author marks each report handled with `mark_feedback_handled`, naming the PR and what changed.
  On 13 Dec 2026, 23 of 45 open reports had been fixed within a day of being sent, but none was marked handled, so the
  list no longer showed what was really open.
- **Experiment on a local VisualCI, never on production.** Run replays, load tests and odd inputs (broken PDFs,
  huge builds, long MCP waits) against a VisualCI on docspring-dev or an agent box, not app.visualci.com. When
  production is the only way, tell the coordinator first and silence or annotate the alerts it will fire. (5 Dec 2026:
  three production alerts, Sentry VISUALCI-PROD-SERVER-7 and -8 and VisualCIRendersFailing, came from our own replays.)
- **Wait on CI through Fleetlayer's messages; never poll GitHub.** Every agent's `gh` shares Nathan's one GitHub
  account and its 5,000 API calls an hour, and on 4 Dec 2026 polling used them up and blocked every session's `gh`.
  No `gh run watch`, `gh pr checks --watch` or loop of `gh` calls, however slow. After a push, `fleetlayer subscribe ci
  --commit` in the checkout brings each workflow's result as a message, ends by itself, and says so if nothing came
  within 45 minutes. Don't act on VisualCI's check suite completing: it can arrive before the last build's check has
  posted.
- A change people using VisualCI can see (a feature, a fix they'd notice, a CLI release, a setting, a price) gets a
  changelog entry in the same PR: its own file in `frontend/content/changelog/`, which
  `node scripts/changelog-entry.mjs <slug> "<text>"` (in `frontend`) names with New Zealand's date and time. The build
  assembles the days (`scripts/changelog.mjs`), so entries from parallel PRs never conflict; don't edit
  `frontend/content/changelog.md`, which holds only the intro. CI fails a PR whose new entry is dated before
  yesterday: rename it to today's date and time before it merges. Internal work (tests, CI, refactors, staff tools)
  doesn't get one.
- Words people and agents read (the app's and the site's text in `frontend/src`, the Markdown in `frontend/content`,
  and the server's MCP descriptions and answers, emails, and PR comment and check text) pass
  `scripts/ci/check_copy.py`. It bans phrases Nathan has struck out and the usual AI tells, and it caps an app string
  at 25 words and a paragraph or server string at 90 (move the detail into a `<Help>` tooltip, or split it). The
  files that were already long when the check arrived have a count in `scripts/ci/copy_lengths.txt` that only goes
  down. A phrase that's right where it is goes in `scripts/ci/copy_exceptions.txt`, with the reason. Rewording an MCP
  description changes the golden tools lists in `app/tests/golden/mcp/`: update them in the same change. A skill's
  name, description or text changes `get_skill`'s goldens: `scripts/ci/check_skills_golden.py --fix` (ci:quick checks).
  (Nathan, 1 Dec 2026: "ai always adds way too much text to uis".)
- No backwards compatibility before launch. There are no old setups to keep working: rename, change formats and
  drop old behaviour outright, with no redirects, aliases, fallbacks or shims for the old way (Nathan, 1 Dec 2026).
- `plugin/skills/` is generated from the docs pages with `skill:` front matter. After editing such a page, run
  `node scripts/skills.mjs` in `frontend` and commit `plugin/` and the files it writes; CI fails when they differ.
  The plugin has no version to bump: Claude Code versions it by its commit, so every commit to main is a new
  version (installed plugins pick it up with auto-update or `claude plugin update`), and `--check` fails when
  `plugin.json` gets a version back. `plugin/` may hold only Markdown, text,
  JSON, YAML and images: the Claude plugin directory refuses anything else from an unverified organization.
- A change to the CLI (crates/visualci-cli or crates/visualci-core) bumps the workspace version in Cargo.toml and
  Cargo.lock's visualci-* entries, and the version defaults in clients/github-action/action.yml and
  clients/circleci-orb/orb.yml. CI's `cli-version` job fails without them; once CI passes on main, the release
  workflow publishes it once production serves that commit (it waits up to 20 minutes, then fails). The docs never name a CLI version: they write `{{cli_version}}`
  (`VISUALCI_VERSION={{cli_version}}`, `github-action@v{{cli_version}}`), which the site build fills in with the newest
  published release (`frontend/scripts/cli-version.mjs`), so they never pin an old CLI or one nobody can download yet.
- Fixtures are test data only: synthetic values, or blank template PDFs someone has checked. Never commit a real
  customer's document or data.
- Build Rust in CI or on a build machine (docspring-dev), not on small agent VMs. The server is app/ (Laravel Rust,
  `visualci-app` in the root workspace, with the CLI and its crates in crates/, whose tests need no database).
  `scripts/on-dev test` runs the crates' tests. app/'s (`cargo test -p visualci-app`) need Postgres and a blob store:
  run them with `scripts/on-dev run` naming `VISUALCI_APP_TEST_DATABASE_URL=postgres://...@127.0.0.1:55433/visualci_app_test_<story>`.
  On docspring-dev that's its own Postgres (a database of your own per story). On a pool box the run starts its own
  Postgres and RustFS in Docker, points the command at them, and removes them when it ends. When a story merges, drop
  its databases on docspring-dev (`visualci_app_test_<story>` and its `_<n>` and `_contention` copies); the hourly
  cleanup drops any test database left idle for 3 days. Every on-dev command
  outside a lease takes a build slot first: the `build` pool's when `.dev-host` says `pool build` or a checkout has no
  `.dev-host`, otherwise the slot its host's line names. Inside a pool lease it builds on the box it was lent
  (`scripts/on-dev host` prints which). Only `ON_DEV_HOST` builds with no slot.
- VisualCI dev ports on docspring-dev: the app 5250 (`SERVER_PORT=5250`, which the Vite proxy defaults to), Vite 5173,
  previews 5180–5199. 5150 is
  Talira's dev server: never use it (on 1 Dec 2026 a VisualCI dev server took it, and Talira's localhost and MCP
  reached VisualCI instead). Production listens on 5150 inside its cluster, which is separate.
- **`DESIGN.md` is the look and the words** of everything people see (the app, the landing page and docs, emails, PR
  comments, the CLI's and the MCP server's text): its words, tokens, components, limits and checklist. Read it before
  changing anything people see, run its checklist before calling it done, and update it in the same PR when you add
  a component or change a rule. Nathan's own words about a screen stand over it: point out the conflict.
- **A PR that changes what people see says who reviewed it**, in a line of its description: `Design review:
  craftsman@agents approved build 5861`, or `Design review: none needed, <why>`. The Design review check fails
  without it when the PR touches `frontend/src`, `app/src/notify`, `app/src/mcp` or `app/resources/views` (tests
  aside); editing the description re-runs it (DESIGN.md's checklist, item 12).
- Any UI design (the landing page, the review UI, emails): load the `hallmark` skill and the frontend design skills
  before writing markup or CSS.
- **Look before you hand anything over.** Before you give anyone a preview link or screenshots (in a message, a PR or a
  page), read every shot yourself at full size. scripts/agents/preview.sh shoots the page its link opens, and a `shoot
  <path>` line in the setup script adds each other page the change touches. `scripts/on-dev capture <part>` takes CI's
  own shots of one part (a state with clicks, such as `app/build/change-group-open`) on a build box, before CI does. Say
  in your message which pages and widths you looked at. (Nathan, 7 Dec 2026: "can't you visually see it", after a second
  wrong try at a change nobody had looked at.)
- **No native `<select>`** anywhere in `frontend/` (Nathan, 8 Dec 2026): use `Select`
  (`frontend/src/components/Select.tsx`, on Radix Select), which is as tall as the inputs and buttons beside it and
  draws its own chevron and list. oxlint's `react/forbid-elements` (`.oxlintrc.json`) fails a bare one.
- A test never skips quietly. When a service it needs (the blob store, Postgres, a forge stub) is missing, it fails
  with a message naming the service: a test that returns early passes in CI. (3 Dec 2026: the server tests that need
  blobs returned early in CI's `test` job, which runs no S3, and passed without checking anything.)
- Migrations run before the rollout, so for a few seconds the previous release serves against the new schema. A
  migration must work with the code before it: add the new column and copy the data in one change, stop reading the
  old one in the same change, and drop or rename it in a later change. A required column gets a default. CI's
  `migrations` job runs scripts/ci/migration_safety.py, which fails a new migration that drops, renames or retypes
  anything main's code still names. This is deploy safety, not backwards compatibility: the old column still goes, one
  release later. (4 Dec 2026, a dropped organizations column failed every request for ~20 s, a new user's first build
  among them.)
- Migrations run in file-name order and the database records each by name. Name a new one
  `YYYY_MM_DD_HHMMSS_snake_case.rs` with a timestamp after every migration on main, and never rename or delete one that
  is on main. If another branch's migration merged first with a later timestamp, rename yours to a newer one before
  merging. A migration on main is never edited either (deployed databases won't run it again): fix it with a new one.
  scripts/ci/check_migrations.sh checks all of this in CI's `migrations` job.
- **New migrations are linted by Squawk** (`.squawk.toml`, `scripts/ci/squawk_migrations.sh`, in the hook and the
  `migrations` job; both skip migrations already on main, `--all-files` too). Keep the SQL in string literals (a raw
  string, a const or straight in `tx.query(...)`), never a `format!`, so the script can read it. Start each with
  `SET LOCAL lock_timeout = '5s';`, and add a foreign key to an existing table `NOT VALID`, then `VALIDATE` it in a
  later migration. Silence a finding only with `-- squawk-ignore <rule>` above the statement, listed with its reason in
  `scripts/ci/suppressions.txt`.
- **An index on a big existing table** needs `CREATE INDEX CONCURRENTLY`, which can't run in a transaction: write that
  migration as `migrate(db: &AnyConnection)`, one statement per query (`2026_12_16_010001_render_queue_index.rs`
  shows the form). Squawk lints it without assuming a transaction, so `CONCURRENTLY` passes. Outside a transaction
  `SET LOCAL lock_timeout` does nothing, and each query may run on a different pooled connection, so there is no lock
  timeout. Keep to statements that take only `SHARE UPDATE EXCLUSIVE` (`CREATE`/`DROP INDEX CONCURRENTLY`,
  `VALIDATE CONSTRAINT`: reads and writes go on), and make each one safe to run again (`IF [NOT] EXISTS`). Then
  silence `require-lock-timeout` and `prefer-robust-stmts` ("missing transaction") with listed ignores that say so.
- The server connects with sqlx's prepared-statement cache off (`config::without_statement_cache`): a migration that
  adds a column makes Postgres refuse an old pod's cached `SELECT table.*` ("cached plan must not change result type").
  Keep it off. `tests/rollouts.rs` fails if it comes back on. (4 Dec 2026, #178's rollout.)
- Every background process (workers, renderers, scheduled jobs) ships with a health check or heartbeat that checks
  the work is done, not just that the process is up, in the same change.
- Production reads its secrets from 1Password through the cluster's ExternalSecrets (talira-ai/infra,
  k3s/resources/visualci/secrets.yaml). Before moving, renaming or deleting one of those items, or changing a field
  name, tell the `talira infra@agents-talira` session so the ExternalSecret changes first: a missing item fails
  every deploy until it does (1 Dec 2026, a vault move held back three releases).
- Deploys: CI pushes the image digest to talira-ai/infra, and ArgoCD polls it every 60 s. A release normally reaches
  production (`https://api.visualci.com/status` `commit`) within about 3 minutes of CI's deploy job. Only call a
  rollout stuck after that, and then ask `talira infra@agents-talira`. The API is on api.visualci.com: the app host
  returns 404 for `/api/v1/*` on purpose.
- **The app's service worker** (`frontend/public/sw.js`, sc-11292) answers app pages from a copy of the shell kept in
  each browser. To turn it off, set `const ENABLED = false` in it and deploy: each browser's worker drops its copy and
  unregisters at the person's next visit. Never delete `/sw.js` instead: browsers keep running a worker whose script
  is gone. The app sends `/sw.js` with `no-cache` (`http::security`) so changes reach browsers at once. The other
  public files carry no cache header from the app, so Cloudflare's Browser Cache TTL gives them its 4 hours.
- Renderers handle untrusted input: they run only on the render node, under gVisor, with no network and no
  service-account token.
- serde_json's `arbitrary_precision` feature is on in app/'s build, so a number inside `#[serde(untagged)]` or
  `#[serde(flatten)]` fails to deserialize (it arrives as a map, not a number). Read such bodies through
  `serde_json::Value` (`domain::lenient`). Tests that build the struct directly won't catch it (4 Dec 2026, visualci.yml
  thresholds and update_project floats).
- Code in a bare `tokio::spawn` task has no app context: `laravel::now()`, the database and the cache panic there. Use
  `laravel::task::spawn` or `context.scope`, and `spawn_blocking` only for pure CPU work on plain data (decoding
  images). Integration tests run inside an app context and won't catch it.
- Before building something other Laravel Rust apps also need (R2 presigned uploads, API key hashing or metering,
  sitemaps, OG images, cookie consent, PostHog, Resend, Polar billing), search Talira and check kitze's packages
  (github.com/kitze/laravel-rust-*) first. Keep VisualCI's own OAuth and MCP code (Nathan, 4 Dec 2026).
- Dependency updates come from self-hosted Renovate (.github/workflows/renovate.yml, renovate.json), signed in as the
  DocSpring GitHub App "DocSpring Renovate": its client ID in the repo variable `RENOVATE_APP_CLIENT_ID`, private
  key in the secret `RENOVATE_APP_PRIVATE_KEY` and in 1Password `docspring-renovate-app-private-key` (nathans-ai-agents). The app is
  installed only on repos that use it; another DocSpring repo opts in by being added to the installation and copying
  the workflow. Updates wait 7 days after release, and routine PRs open on Tuesday mornings (Auckland). Nothing
  automerges: merge a Renovate PR like any other (CI, the VisualCI review, the merge queue). The app's base
  images update through their `FROM` digests (a rolling tag's new digest has no release date, so it skips the 7-day
  wait). The renderer's are bumped by hand with `DEBIAN_SNAPSHOT` (above), and so is the Rust toolchain:
  rust-toolchain.toml, the rust `FROM`s, the rust line in .github/mirror.txt and the workflows' rust container images, which
  `scripts/ci/base_images.sh` checks agree. The workflows' other images are bumped by hand in .github/mirror.txt. Rust
  dependency updates wait for a tick on the dependency dashboard, because any change to the root Cargo.toml or
  Cargo.lock rebuilds the renderer.
