# VisualCI

Visual regression testing for documents first (PDFs and their pages), plus browser and mobile screenshots. The
design is in `docs/design.md`; read it before changing the architecture, and update it in the same change when you do.

## Rules

- No backwards compatibility before launch. There are no old setups to keep working: rename, change formats and
  drop old behaviour outright, with no redirects, aliases, fallbacks or shims for the old way (Nathan, 1 Dec 2026).
- `skills/` is generated from the docs pages with `skill:` front matter. After editing such a page, run
  `node scripts/skills.mjs` in `server/frontend` and commit `skills/`; CI fails when they differ. Bump the version in
  `.claude-plugin/plugin.json` and `marketplace.json` when a skill changes.
- A change to the CLI (crates/visualci-cli or crates/visualci-core) bumps the workspace version in Cargo.toml and
  Cargo.lock's visualci-* entries. CI's `cli-version` job fails without the bump; once CI passes on main, the release
  workflow publishes it. The docs' `VISUALCI_VERSION=` lines pin a published release (`scripts/site.mjs` checks it
  exists): move them to the new version in a commit after its release is out. The docs must never describe a CLI
  nobody can download.
- Fixtures are test data only: synthetic values, or blank template PDFs someone has checked. Never commit a real
  customer's document or data.
- Build Rust in CI or on a build machine (docspring-dev), not on small agent VMs.
- VisualCI dev ports on docspring-dev: Rust 5250 (the development default), Vite 5173, previews 5180–5199. 5150 is
  Talira's dev server: never use it (on 1 Dec 2026 a VisualCI dev server took it, and Talira's localhost and MCP
  reached VisualCI instead). Production listens on 5150 inside its cluster, which is separate.
- Any UI design (the landing page, the review UI, emails): load the `hallmark` skill and the frontend design skills
  before writing markup or CSS.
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
- Renderers handle untrusted input: they run only on the render node, under gVisor, with no network and no
  service-account token.
