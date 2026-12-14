# Demo and screenshot seeds

- **A new seed gets an organization of its own**, with its own admin, and its builds are seeded before
  `fix_ids_and_times(spread_until)` (`demo/times.rs`). Adding builds or users to `acme`, `side-project` or another seed's
  organization moves the ids, times and counts of shots that have nothing to do with your change (8 Dec 2026: 64
  knock-on changes; 12 Dec: 168).
- **Each email address, organization slug and login is used by one seed only.**
  `every_demo_seed_has_its_own_emails_organizations_and_logins` (`tests/screenshots_seed.rs`) fails naming both files
  when one is reused. Run it before the seed run, which only says the database refused a duplicate.
- **List a new organization in `tests/screenshots_seed.rs`'s plans** and sign its shots in as its admin in
  `scripts/screenshots/pages.mjs`.
