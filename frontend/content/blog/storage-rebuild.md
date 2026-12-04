---
title: How VisualCI stopped storing what didn't change
description: A VisualCI build used to write a row for every snapshot and page, changed or not, with each page's text stored twice. The rebuild stores text once by hash, writes page rows only for real changes and points unchanged groups at the build that holds them. Page rows per build fell from about 241 KiB to about 6.2 KiB.
date: 2026-12-05T13:00:00+13:00
author: Nathan Broadbent
draft: true
---

VisualCI compares the PDFs, screenshots and text snapshots a test suite produces with the versions you approved. Most of what a CI run sends is unchanged. Until this week, VisualCI's database didn't reflect that. Every build wrote a row for every snapshot and every page, unchanged ones included, and each page row carried the full text of both versions.

We rebuilt the storage when VisualCI's server [moved to Laravel Rust](/blog/laravel-rust-rewrite/) on 3 December. These are the numbers from production before and after, and how it works now.

## What we measured first

On 3 December, before the change, production had:

- 49,554 page rows taking 62.2 MiB, over 264 builds: about 241 KiB a build.
- Page text stored inline, 119 MiB raw and 59 MiB on disk after Postgres's default compression.
- About 271 snapshot rows a build for our own project, docspring/visualci, nearly all of them unchanged.

In the development database, 75% of page rows belonged to snapshots that hadn't changed, each one still carrying its page's text.

The question that started it was mine: "for a build with zero changes and ~4000 images, can we just skip writing 4000 rows to the db?" And then: "if 1 out of 4000 images changes we write the other 3999 unchanged rows as well? why do that?"

## Text is stored once

Images and PDFs were already stored once, by SHA-256, across every project. Page text now works the same way. A page row keeps `head_text_sha` and `base_text_sha`, and the text itself lives in a `texts` table keyed by its hash, one row per distinct text.

Before, a text snapshot's whole file was stored twice in every page row (the old version and the new one), and a PDF page's extracted text was too.

## Page rows only for changes

A page row is written only when a comparison found something: a changed, added, removed or failed page, or one accepted as a variant or ignored. An unchanged page isn't stored at all. When the review page or the API asks for it, the server builds it from the snapshot itself: the render's page images, text hashes and fingerprints for a PDF, the blob for an image.

## Unchanged groups point at their baselines

Large suites are split into groups by path. The CLI sends a hash for the whole manifest and one per group, and the server checks each group against the baseline. Each group checked costs one credit.

Storage now uses the same groups. Every build has a `build_groups` row per group, with its key, hash, snapshot count and a `source_build_id`. When one earlier build holds all of a group's baselines, `source_build_id` points at that build and the group writes no snapshot rows. A build of 4,000 images that matches its baseline completely writes one row per group and nothing else.

References are always one hop: a build points straight at the build that holds the rows, never at a build that points somewhere else. Everything that reads a build goes through one view, `effective_snapshots`, which returns the build's own rows plus the source build's rows for each sourced group. A sourced row shows as unchanged in the build reading it, and never carries the holding build's review or state.

The server also cleans up after processing. When every row in one of a CI build's groups is unchanged and matches its baseline, it deletes those rows and points the group at the build that holds them. That happens whichever client sent the build.

## After

Measured on production on 4 December at 23:23 UTC:

- Page rows take 8.9 MiB over 1,481 builds: about 6.2 KiB a build, roughly 39 times less than before.
- All page text together is 1.3 MiB, against about 59 MiB on disk before.
- docspring/visualci writes about 35 snapshot rows a build, down from about 271.

Storage now grows with real changes, not with the number of CI runs. An unchanged run writes a few `build_groups` rows, and a run with changes writes rows for what changed.

## What it cost

**Old builds can't always be deleted.** Sharing rows instead of copying them means a build that other builds point at has to stay. Retention keeps every build that a kept build sources from, and `source_build_id` has no `ON DELETE`, so deleting a held build fails instead of quietly breaking the builds that read it. A nightly check alerts us if any group resolves to zero rows.

**Checking the blob store got harder.** Blobs are shared by content across every project. The first production run of our integrity check reported 1,473 files as missing. All of them were the source files of PDFs whose pages had already been drawn from another file with the same fingerprint, so VisualCI never asked for them and never stored them. Another 46 files had never been uploaded because their 6 builds failed before they finished. We narrowed the check to the files a snapshot actually needs, and it now reports 0.

**No migration.** VisualCI hadn't launched, so we chose not to keep backwards compatibility. On 3 December, after a backup, we dropped production's schema at 04:36 UTC, and the new server rebuilt it on the new schema at about 04:40 UTC, when it went live. Each project then ran CI again and re-approved its baselines. That's why there's no migration time to report.

All of this is open source in [DocSpring/visualci](https://github.com/DocSpring/visualci). The design is in `docs/design-storage.md`, and the work landed in [#46](https://github.com/DocSpring/visualci/pull/46) (manifest and group hashes), [#59](https://github.com/DocSpring/visualci/pull/59) (blob storage and page texts) and [#73](https://github.com/DocSpring/visualci/pull/73) (processing groups from the build that holds them).
