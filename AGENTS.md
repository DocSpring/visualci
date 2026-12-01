# VisualCI

Visual regression testing for documents first (PDFs and their pages), plus browser and mobile screenshots. The
design is in `docs/design.md`; read it before changing the architecture, and update it in the same change when you do.

## Rules

- No backwards compatibility before launch. There are no old setups to keep working: rename, change formats and
  drop old behaviour outright, with no redirects, aliases, fallbacks or shims for the old way (Nathan, 1 Dec 2026).
- Fixtures are test data only: synthetic values, or blank template PDFs someone has checked. Never commit a real
  customer's document or data.
- Build Rust in CI or on a build machine (docspring-dev), not on small agent VMs.
- Any UI design (the landing page, the review UI, emails): load the `hallmark` skill and the frontend design skills
  before writing markup or CSS.
- Every background process (workers, renderers, scheduled jobs) ships with a health check or heartbeat that checks
  the work is done, not just that the process is up, in the same change.
- Renderers handle untrusted input: they run only on the render node, under gVisor, with no network and no
  service-account token.
