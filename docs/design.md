
# VisualCI: design (draft, 26 Nov 2026)

Visual regression testing for **documents first** (PDFs and their pages), plus browser and mobile screenshots. DocSpring
is the first customer. It's also a multi-tenant SaaS on visualci.com with credit billing, and an open-source
self-hostable version.

## Background

- Existing visual testing services (Percy, Chromatic, Argos, Lost Pixel, Applitools) are built around browser
  screenshots taken on the client. None of them take a PDF, render it in one consistent environment, or understand
  pages. Teams that generate documents (invoices, statements, reports, labels, contracts) check them by hand or with
  home-made scripts.
- DocSpring is the first user. Today it rasterizes PDFs with PDFBox at 140 dpi and compares the pages with committed
  PNG baselines, kept twice (`ci` and `local`) because Macs and Linux rasterize differently. Failed images are
  scattered across parallel CircleCI jobs and fetched back with brittle scripts. Its suites: 83 PDF acceptance
  tests (179 page images), a page design library (17 designs, typical and long data), ironpress's parity suite
  against Chrome (about 1,725 cases), plus browser and iOS simulator screenshots.
- The original idea (2024) covered: upload screenshots or PDFs, a `pending/ok/fail` CI status API, variants for
  flaky images, SHA256 dedup with a hash check before upload, pausing CI instead of failing,
  per-key thresholds, test-name context, renderer version tags, credit pricing, an open-source self-hostable version
  plus a hosted SaaS, and trash and garbage collection.
- Argos (MIT) was evaluated in November 2026: its review model (SHA256-addressed uploads, diffs skipped for
  identical files, per-branch baselines, a pending GitHub check until approval, ignore rules for flaky diffs) is
  good and is borrowed here. It has no PDF input, server-side rendering, PDF fingerprint or page-aware diffs.
- Later, the same engine can check design-system conformance ("does this screen match its sibling views"), which no
  incumbent does.

## Principles

1. **Render in one place.** Sources (PDFs, DOM snapshots) are rendered by the service in pinned images, so a Mac
   and CI get identical pixels and there's one set of baselines. Client-rendered images (iOS simulator, native apps)
   are accepted, with a platform tag.
2. **Hash first, at every level.** Source fingerprint → render cache → image key → diff cache. A run where nothing
   changed costs a few small API calls and no uploads, renders or diffs. This is also the cost model behind the
   pricing.
3. **Strict by default for documents.** With a pinned renderer, any pixel difference in a PDF is real. Tolerance
   for anti-aliasing is opt-in (per project, test or snapshot) and mainly for browsers.
4. **Pages are first-class.** Page counts, inserted or removed pages lined up, and a text diff per page.
5. **Never fail CI on a reviewable change.** The CI job passes; a GitHub check stays `pending` until a person
   approves (Argos's model).
6. **Agents are first-class users.** CLI and MCP, with machine-readable diffs.

## Concepts

| Concept | Meaning |
|---|---|
| Organization | Tenant, billing account (credits). Members (admin, member or read), mostly derived from its projects' repositories on their forge |
| Project | One test suite's namespace, such as `docspring/pdf-acceptance`, `docspring/browser` or `ironpress/parity`. Settings: default thresholds, base branch, review rules |
| Build | One CI run (or local run) of a project: commit, branch, PR, parent commits, `mode` (`ci` or `local`), shards. States: `receiving → processing → (passed \| changes \| failed)` |
| Snapshot | A named item in a build. `name` is stable across runs (`invoice_typical`, `signup_form/dark/1280`). Kind: `document` (pages beneath it), `image`, `text`. A text snapshot has a format: `text`, `json` or `html` (see Text snapshots) |
| Source | What the client sent: `pdf`, `dom_snapshot` or `image`, identified by its **source fingerprint** |
| Renderer | A pinned rendering environment: `id = engine + version + image digest + settings` (for example `pdfbox-3.0.5@sha256:…/dpi=140`). Part of every render cache key |
| Render | `(project, source fingerprint, renderer id) → [page image keys + page text keys]`. Cached per project: the fingerprint is the client's word, so a render is never shared with another account |
| Blob | Content-addressed bytes in R2, keyed by `sha256`, deduplicated across all tenants |
| Baseline | The approved snapshot for a name on a lineage (see Baselines) |
| Variant | An extra accepted image for a name (a flaky render). Matching any variant counts as a match |
| Diff | `(base image key, head image key, diff settings) → score, changed-pixel count, mask, bounding boxes, fingerprint`. Cached, so the same pair is never diffed twice |
| Ignore rule | A diff fingerprint accepted as noise for one snapshot name (Argos's model), with an optional "after N occurrences". For text snapshots, a project's JSON paths and regular expressions whose matches are ignored; for images, masked areas (`region`, `rects`) left out of the diff |
| Config | `visualci.yml` in the repository, validated by the CLI and the server and stored on the build (`builds.config`). Each build uses its own commit's file; fields it sets (ignore rules, thresholds by glob, PDF engine and DPI, CI mode) override the project's settings for that build (`domain::build_settings`). A stored file that no longer validates (a later, stricter version, or a parsing bug) is never treated as absent: processing fails the build with `error_code` `config_invalid` and an error naming the field, early comparisons and uploads refuse with the same message, and views of a build compared before its file stopped validating add it to the build's warnings |
| Review | Approve or reject a build, or individual snapshots. Approval moves the baseline |

## The pipeline

```
client (CLI / Ruby gem / JS SDK)
  1. POST /builds  {project, commit, branch, pr, parents, mode}
  2. POST /builds/:id/snapshots  [{name, kind, sha256, fingerprint?, size, threshold?, meta}]   (batched)
       ← per snapshot: "known" | "upload": presigned R2 URL
  3. PUT only the sources the server lacks (PDF bytes, DOM snapshot bundle, PNG), or, past 200 new files in a
     request, one bundle of them (POST /builds/:id/bundles, PUT, POST …/complete: sc-8868, below)
  4. POST /builds/:id/finalize  (or once per shard; the build closes when all shards finish)
server
  5. per snapshot: render cache hit?  no → enqueue render (render node, gVisor)
  6. per page/image: same key as a baseline or variant?  yes → unchanged (no diff)
  7. diff cache hit?  no → enqueue diff
  8. ignore rules, then build summary → GitHub check
client
  9. --wait: poll or stream until done; exit code by mode (see CI behaviour)
```

Step 2 names each file by its SHA-256, and the fingerprint is optional (sc-8999). Unchanged screenshots are
byte-identical from run to run, so the file's hash finds them: the client needn't decode every image to fingerprint
it. The server answers per file whether it has it, and for a file it has, the snapshot takes the fingerprint stored
on its blob. For a new file, the server computes the fingerprint once the bytes arrive and keeps it on the blob: an
image's pixel fingerprint when processing starts (`processing::fill_image_fingerprints`, outside any transaction, one
statement for the snapshots), and a PDF's fingerprint from the renderer, which computes it from the file in its
sandbox and reports it with the pages (a PDF it has no fingerprint for yet is drawn under its file's hash, and the
render moves to the fingerprint when the project has none under it). A re-encoded file (the same pixels in new bytes,
after a browser upgrade) is uploaded once and kept as its own blob under its own hash, with the same fingerprint, so it
compares unchanged and later runs match it by hash with no upload or decode. Blobs are never merged by fingerprint.

The CLI sends images by their hash alone and the server fingerprints them (Nathan's decision, sc-8999). PDFs still
carry the CLI's fingerprint (with the same open-source library the server and renderer use): a PDF's bytes change on
every run (creation dates, IDs) while what it draws doesn't, so without it every PDF would be uploaded, and drawn, on
every run. CLIs before 0.2.20 send every fingerprint, and the server takes them as they are. Registration costs the same few statements for 1
snapshot or 1,000 (the blobs' upsert and read, one renders query, the snapshots' upsert).

### Bundle uploads (sc-8868 part 3)

A request that needs more than 200 new files (the CLI decides, per registration batch, and only up to 1 GiB of them)
sends them as one tar.zst whose entries are named by their SHA-256: `POST /builds/:id/bundles` declares each file's
hash and size and the compressed size, the answer's URL is signed for exactly that size for 15 minutes, and
`POST /builds/:id/bundles/:bundle/complete` (pending → uploaded, a conditional update) queues `bundles.unpack`.
Both are safe to retry: declaring the same files and size again while the bundle is pending returns it with a fresh
URL, and completing it again answers with its state (409 only once it's expired). A file may be in only one open
bundle of a build (checked under a lock on the build row), which also bounds how many bundles a build can hold open. A bundle is untrusted, so `domain::bundles` limits what can be declared (only this build's
registered hashes, 1,000 files, 1 GiB, a compressed size the files could fit in) and the job copies the object to a
local file and reads it twice with `visualci_core::bundle::for_each_file`, which takes regular files only (no links,
devices, folders, or GNU and pax extension headers), and refuses past the entry count, a file's size or the declared
total from each header before reading its bytes, so a zstd bomb stops at the limit. The first pass checks every entry
(declared, not seen before, its declared size, its bytes hashing to its name) and that every declared file is
there; only then does the second store the files the bucket lacks. A bad bundle stores nothing, ends `failed`, and its
build fails with `error_code` `bundle_refused` and the reason. A store that fails part-way (a download or put error,
each put tried three times, or the 14-minute timeout) isn't the bundle's fault: the files stored so far are kept, the
bundle goes back to uploaded with `attempts` counted, and the sweep dispatches it again; the third such failure fails
it. Processing waits while a build has a bundle uploaded or
unpacking, and the job runs the build again when it's done. The build sweep dispatches again an uploaded bundle no job
took (10 minutes, bumping its `updated_at` so the next sweeps leave it to that job), tries again one whose unpacking stopped (20 minutes: a killed worker counts as an attempt, the third fails it), and deletes the objects of bundles older than an
hour (a pending one is expired first, in one conditional update, so a bundle completed meanwhile keeps its object). A bundle declared and never completed holds nothing up: its files are missing, as any never uploaded.

### Large suites: manifest and group hashes (sc-8868)

A run of 500 or more snapshots (the CLI decides; `VISUALCI_GROUPS` overrides) first sends `POST /builds/:id/groups`:
a hash of the whole run and one hash per group of names (a name's group is its path without the last two segments,
or its first `group_depth` segments). Hashes come from `visualci_core::manifest`, over each snapshot's name,
platform, kind, fingerprint and comparison settings, so the CLI and the server compute them the same way. A client
that doesn't decode images sends `image_hash: sha256`, and an image's entry then holds its file's SHA-256 on both
sides. The
server computes the baseline's side from its own rows (`baselines::resolve`), never from a client's claim, records
each group in `build_groups` and answers which groups differ. The client sends only those groups' files.

When the build processes, the snapshots of matched groups (all of them, when the whole run matched:
`builds.manifest_same_as_build_id`) are carried forward from their baselines, as a subset build's missing snapshots
are, so every later reader sees a complete build. A matched group costs `CREDITS_PER_GROUP_CHECK` (1) and a matched
run 1 in all; changed groups' snapshots are charged as usual. A group can be sent by one shard only. The UI and
`get_build` show the matched groups collapsed ("N groups unchanged, the same as #M").

### Source fingerprints

- **PDF, byte-stable producers** (ironpress, which has no dates, IDs or Producer): `sha256(bytes)` is enough. It's
  also tried first for every PDF.
- **PDF, "what's drawn" fingerprint** (PDFBox merges, Chrome, older PDFs; it replaces the regex
  `DeterministicPDFHash`, which misses compressed and XMP metadata):
  1. Parse (lopdf or qpdf), decompress every stream, ignore object numbers and xref layout.
  2. Drop the `/Info` dictionary, the catalog's `/Metadata` (XMP), the trailer's `/ID` and `/Producer`/`/CreationDate`
     anywhere.
  3. Normalize font subset tags (`ABCDEF+Helvetica` → `+Helvetica`), since some producers randomize them.
  4. Per page, hash in order: MediaBox, CropBox and Rotate, the decompressed content stream bytes, and every resource
     the page uses, recursively, by the hash of its decompressed stream and normalized dictionary (fonts, XObjects,
     images, patterns, ExtGState). Annotations that are visible are hashed through their appearance streams.
  5. Document fingerprint = hash(page fingerprints) + algorithm version.
  - **Page fingerprints are the alignment key**: an inserted page shows up as one insertion in a sequence diff (LCS)
    of page fingerprints, not as N changed pages.
  - Validate it on DocSpring's corpus: the same input rendered twice must give the same fingerprint for every test,
    including `combining_pdfs_spec`. A fingerprint that changes when it shouldn't costs one render; it's never wrong,
    because identical renders still dedup by image key.
- **DOM snapshot**: the client serializes the page (fork or reuse Percy's MIT `@percy/dom`: inlines form state,
  canvas → image, shadow DOM, iframes). The bundle is HTML plus a resource manifest `{url → sha256}`. Fingerprint =
  hash(normalized HTML, sorted manifest, viewport, device scale factor, color scheme, user agent class). Resources
  are uploaded content-addressed, so only the new ones go up.
- **Image** (client-rendered): `sha256` of the decoded RGBA pixels plus dimensions, not the file bytes, so PNG
  encoder differences don't matter. The server computes it from the uploaded file (`vci-img-1`); clients send the
  file's hash. Tagged with `platform` (`ios-26.1/iphone-16`), which is part of the snapshot's
  baseline key.

### Renderers

- `pdf-raster`: PDFBox (DocSpring's current choice, 140 dpi) and mutool, and later pdfium, each pinned in an image
  with fonts. A project picks its engine and dpi, so DocSpring can keep PDFBox at 140 dpi and its 179 `ci` baselines
  carry over unchanged. Each page's text comes out alongside (PDFBox or mutool text extraction) and is stored as a text
  blob. PDFBox runs through VisualCI's own rasterizer (docker/renderer/VisualciRender.java): `pdfbox render`'s drawing
  and options, but a form whose fields' appearances can't be refreshed (a missing or unusable `/DA`) is drawn anyway,
  field by field with Helvetica in place of the font its `/DA` names (keeping the size and colour), and a page PDFBox
  can't draw comes out blank at the page's size while the other pages draw. Either way the render keeps a warning
  (`renders.warning`, one line each) that get_build, get_snapshot and the review UI show with the snapshot (sc-10019).
  A page asking for more than 20,000 form XObject draws (forms shared across levels of nesting are drawn once per
  path to them, so a small file can ask for millions) is drawn without the rest, with a warning, rather than running
  into the timeout. Page text (mutool) gets 30 s, after which the pages have none and the render a warning: MuPDF
  walks the same draws, and took 160 s on one such page (sc-10424).
- An encrypted PDF the renderer can't open (a user password, or certificate encryption: `/Adobe.PubSec`) isn't a
  failure: the render is done with no pages, `encrypted: true` and an `encrypted:` warning the UI explains, and it's
  compared by its fingerprint: unchanged when that's the same, changed when it isn't. A PDF with only an owner
  password opens with the empty user password and draws (sc-10424). Where the fingerprint is its structure (sc-10569),
  the renderer also reports that structure (`structure`: each page's size, its encrypted content length and a hash of
  the rest, and the document's settings), kept in `renders.structure`; the snapshot page and get_snapshot list what
  changed from the base's (`structure_changes`), or say the base was rendered before structures were kept.
- A PDF whose page tree has no pages (FOP's tests write some) isn't a failure either: when the engine draws none and
  lopdf reads the PDF with no pages, the render is done with none, `empty: true` and an `empty:` warning, shown as "No
  pages". A base with pages makes it a change; another PDF with none is the same, whatever its bytes.
- A render failure is permanent when the PDF itself can't be read or drawn (PDFBox's parse errors, MuPDF's errors, no
  page that draws, over the size limit or the pixel budget): the renderer says so, the render's attempts are used up,
  its `fault` is `input`, its snapshot says the PDF can't be read or drawn, and later builds sending the PDF fail their
  snapshot at once. `visualci_renders_finished_24h` counts such failures under `fault="input"`, apart from the
  renderer's own (`fault="renderer"`), which the alert reads. Timeouts, out-of-memory, a full disk or a page that
  couldn't be written, an engine that exits cleanly with no pages for a PDF that has some, an unknown engine, killed engines and storage or API
  errors are transient, and the next build that needs the PDF draws it again, up to three attempts. A renderer version
  bump draws
  every PDF afresh, permanent failures included. CI draws `crates/visualci-renderer/tests/fixtures` with the image
  (scripts/ci/renderer-fixtures.sh).
- `chromium`: headless Chromium, pinned, run with **no network**. Every resource comes from the snapshot bundle, so
  hostile snapshots can't reach anything, and pages can't vary by network timing. Waits for fonts, then captures full
  page or viewport.
- All renderers run on `render-1` (tainted `talira.ai/untrusted`, RuntimeClass `gvisor`), with no service-account
  token and egress only to the API and R2. They pull jobs from the queue through the API, not straight from Postgres.
- A render's life: `queued` → `rendering` (claimed, with its own token) → `verifying` (reported) → `done` or `failed`.
  The report (`POST …/renders/:id/complete`) answers at once whatever the page count: the server checks the pages'
  shape, stores their texts and keeps the pages in `renders.report`, and the `renders.finish` job checks every page
  image in the blob store (16 at a time), records the pages and wakes the builds waiting on it. A run holds the render
  while it works (`finishing_until`), proofs are deleted only once the outcome is written, and every final write holds
  only while the render is still in the state it expects (`verifying`, or `rendering` under the same claim), so a late
  write never overwrites a render the sweep or a new claim took. A report sent again after it went through (its answer
  lost) changes nothing. The renderer sends its uploads, page images and report again on a connection error, a 5xx or
  a 429, with a doubling wait, until 540 s after its claim (each try's timeout cut to the time left; 320 s after
  SIGTERM, within the pod's 330 s grace period), and touches its liveness heartbeat while a render is in hand. The
  scheduler's sweep (every minute, 500 renders a statement, each waiting build woken once) queues a render again when
  its claim is 10 minutes old (the renderer went away), fails it once its 3 attempts are used, queues a check again
  for a `verifying` render no run is working on (at most every 2 minutes, `verify_checked_at`: a lost job, or one an
  old worker refused as unknown during a deploy), fails one still `verifying` an hour after its report, and fails a
  deleted project's renders ("its project was deleted"; claims skip them). A project restored within its 7 days finds
  those renders failed: its next build queues them again (`find_or_queue` takes a failed render back while it has
  attempts left: the failure itself uses none, though a claim before it used one), while its builds that were waiting
  concluded failed.
  `/internal/renderer/metrics` reports `visualci_renders_overdue` and `visualci_builds_processing_overdue`, which stay
  at 0 while the sweeps run; deleted projects are left out of them and of `/status`. (5 Dec 2026: a 144-page report
  checked every image in the request, ran past the web server's 30 s limit, and the render stayed `rendering`.)

### Diffing

- A Rust diff worker with two metrics per pair:
  - **exact**: number of changed pixels and the fraction changed. That's today's Imatcher-style threshold, where a
    single checkbox is about 0.00002 and DocSpring's threshold is 0.000001. The default for documents is 0 changed
    pixels.
  - **perceptual**: YIQ colour distance with anti-aliasing detection (pixelmatch/odiff style), for browsers.
- Output: changed-pixel count, bounding boxes of changed regions, a mask PNG, an overlay PNG and a **diff
  fingerprint** (a hash of the quantized mask) for ignore rules.
- Different page sizes are a "size changed" result shown side by side, not an error.
- Later: layout-shift detection (content moved down by N px), which fits page-break regressions.

### Documents and pages

- A document snapshot holds N page images, N page texts, the page fingerprints, and the page count.
- Comparing documents: LCS on page fingerprints, falling back to page text similarity. That gives
  `unchanged / changed / inserted / removed` per page, and the UI lines them up.
- Text diff per page, plus a document-level "moved" view: lines whose text moved to another page ("Item 45: page 2
  → page 3"). That's the clearest signal for page-break bugs.
- Page-count assertions are free: a changed page count is always a change.

### Text snapshots

Every other snapshot test (API responses, serialized React or component trees, emails, generated config) is reviewed
the same way as a screenshot: a change keeps the GitHub check pending instead of failing CI (Nathan, 30 Nov 2026).

- All of them are `kind = 'text'`, with a `format` column: `text`, `json` or `html`. The format comes from the
  client's `format` field, else the content type, else the file's extension. One kind keeps billing simple: a changed
  text snapshot is a text diff (`CREDITS_PER_TEXT_DIFF`), whatever its format.
- They're normalized on the server when compared (`visualci_core::snapshot_text`), base and head both in the head's
  format: JSON parsed and printed with sorted keys and two-space indentation; HTML through a lenient tokenizer that
  lowercases names, sorts attributes, collapses whitespace in text and puts one node per line (`pre`, `textarea`,
  `script` and `style` content kept); JSON that doesn't parse is compared as plain text, with a note. A change only
  in key order, attribute order or whitespace is unchanged, so it costs no diff.
- Ignore rules: JSON paths (`$.a.b`, `[n]`, `[*]`, `.*`, `$..key`) and regular expressions, always scoped to a
  snapshot glob (`visualci_core::config::ScopedIgnoreRule`; there are no global rules). They come from the build's
  `visualci.yml` when it has `ignore`, else the project's (`projects.ignore_rules`), plus rules set in the test for
  one snapshot (`snapshots.ignore_rules`). The head's rules apply to both sides, so a new rule hides a value without
  re-approving the baseline. Matches become `[ignored]` before comparing. They're checked when saved.
- Image masks (sc-9018): the same scoped rules can carry `region` (edge bands: `top`, `bottom`, `left`, `right`, in
  pixels) and `rects` (`x`, `y`, `width`, `height`). For images and rendered pages, `BuildSettings::image_mask`
  collects the areas of every rule in force that matches the snapshot (the build's file, else the project's: the same
  model as text rules, read from `builds.config` when the build is compared or viewed, never from a later file).
  `diffs::find_or_compute` resolves them against the diff's canvas (`ImageMask::resolve`) and diffs with
  `visualci_core::diff::diff_masked`: masked pixels are never changed, so they stay out of the counts, the regions
  and the fingerprint, and the overlay hatches them. The mask's hash is part of the diff cache key. The result keeps
  `masked` (the areas) and `masked_pixels` (the differing pixels they hid); a page that differs only there is
  `masked`, and counts as unchanged. A new mask is a "hides more" change, so it brings the `visualci.yml` item. Not
  done: a ±1 px shift tolerance.
- The page row keeps the normalized texts, so the review shows what was compared: a unified diff with line numbers
  (3 lines of context, folded in the web app, `?context=all` for every line) and, for JSON, the changes by path
  (`items[3].price: 10 → 12`), arrays aligned by element so an insertion is one change.
- Test frameworks' snapshot files are split on the client (`visualci_core::adapters`, `visualci upload --from`):
  Jest and Vitest `.snap` (one snapshot per `exports[...]`), insta `.snap` (header dropped), syrupy `.ambr` (one per
  `# name:`) and rspec-snapshot `.snap` (one per file). Names are the file's path without `__snapshots__/` and the
  extension, then the test's name.

## Baselines and review

- **Baselines are per snapshot**, in two layers (`domain::baselines`):
  1. The **anchor**: the nearest ancestor commit's approved CI build of the suite, else the newest approved one on the
     build's **base branch** (`builds.base_branch`: the branch its pull request merges into, the API's and MCP
     `create_build`'s `base_branch`; ignored without a pull request or on the default branch), else on the default
     branch. Every build records
     every snapshot, so the anchor has each one's approved state at that commit. The anchor is the build shown as
     "compared with #N", and its approved visualci.yml is what a config change is compared with. **Only an approved
     build is ever an anchor** (approved in review, or approved on its own: the default branch's first build, or one
     with no changes); never a pending, rejected or failed one, the pull request's own earlier run included. A pending
     anchor once stood for whatever it had been compared with: a rerun of a pull request's commit compared with its
     own unreviewed build, and so with a branch that wasn't the default any more, hiding the pull request's changes
     (sc-9247, the daisyUI case study). An empty build that follows another (`covered_by_build_id`, a rerun of failed
     jobs) is never an anchor either: it mirrors that build's review state but holds no snapshots, and that build is on
     the same commit. Per-snapshot approvals of a pending build aren't lost: they're rows in
     `baselines`, laid on top below.
  2. **Approvals since** (`baselines` table, one row per approved change or removal, with build, commit, branch,
     environment and mode): rows newer than the anchor are laid on top, CI approvals on the build's ancestry and any
     approval on its own branch. "Newer" is by id, or by commit: an approval at a commit nearer than the anchor's in
     the build's history counts even when the anchor was built later (a PR build approved in part before main built its
     parent commit). Approving three of four changes keeps those three. Rejecting withdraws the rows. For local
     environments, CI approvals on the base branch (and the default branch when the anchor came from it) count too.
  3. **Merges**: the GitHub App's `pull_request` webhook (`/webhooks/github`) copies a merged pull request's current
     CI approvals to the base branch at the merge commit (rows with approval `merged`). They count for builds whose
     history has the merge commit and whose anchor doesn't, so a squash merge doesn't ask for the same approvals
     again, and a later approval on the base branch wins. Installation events keep projects' installations current.
     This is the only way a pull request's approvals reach its base branch: a build never takes approvals from a
     branch outside its history.
  4. **Carried approvals** (`domain::carried_approvals`, in the conclusion's transaction): a rebase moves the anchor to
     a newer default-branch build, so the branch's earlier approvals stop counting as rows "since" the anchor, and its
     added snapshots would wait for the same review again (DocSpring PR #1487). A CI build carries an earlier build's
     approval on the same branch, suite and environment when the reviewer saw exactly this: an added snapshot with the
     same content (fingerprint), or a changed one whose content and base's content are both the approved change's.
     The row has approval `carried`, the original approver and `review_id`; the snapshot reads approved, and a build
     whose every change carried concludes approved, and its check says "approved earlier on this branch by …". Only
     an approval that still stands carries: it's still the branch's newest approved version of that snapshot (a later
     row with other content means the branch moved on, and going back is a regression to review: review of #289), it
     wasn't withdrawn (its rows are gone; a carried row needs its original review's row), and nobody rejected that
     content on the branch after it was approved (by the reviews' times, so an older pending build rejected later counts). Rejections don't carry; neither does
     anything on a snapshot with an open comment thread, or in a build with a failed snapshot. Other branches'
     approvals stay a hint (`approved_elsewhere`). A changed page whose image is the branch's newest approved one
     already passes in comparison (the exact-match pass below), whatever its base.
- **A pull request compares with its base branch.** A pull request into a release branch, a stacked pull request, or
  a fork whose default branch differs compares with what its base branch approved (the merge-base's approved build when
  the history reaches it, else the base branch's newest approved build), not the default branch's baseline; the
  default branch only when nothing names a base or the base branch has no approved build. For that build the base
  branch takes the default branch's place in the anchor's walk back, local environments' rows and the exact-match
  passes, and the default branch's approvals count only through the build's history (a PR into release-1 never
  passes on main's newer approval). (sc-9247: a PR into `replay/c1e1e11-base` compared with the default branch's
  daisyUI 5.8.3.)
- **Nothing becomes a baseline unreviewed.** A CI build with nothing at all to compare against (no anchor and no
  approval on its branch, its base branch or the default branch) is approved on its own when it's the suite's first:
  on the default branch, or a pull request's first build on its branch. It has no change to review, and its check
  passes as "First build: N new snapshots, nothing to compare". A pull request's approvals reach the base branch at
  the merge, so the base branch's first build compares with them (antvis/l7's first pull request, into a branch with
  no builds, waited on a review of 18 new snapshots, 11 Dec 2026). A later build on the branch with nothing to compare
  (a rerun beside a build waiting for review), a push to another branch, and a fork pull request's build wait for
  review. A build with no changes is approved on any branch (it records nothing). A build never takes an unrelated
  branch's approvals. (An unreviewed pull request's first build once became the baseline for unrelated branches,
  through a fallback that took any branch's approvals.)
- **Trust**: a local approval counts on its own branch only (never through ancestry), so CI on that branch matches a
  laptop's approved PDFs and text, with "approved locally by … on …" on the snapshot. From a working tree with
  uncommitted changes, an approval sets only that environment's screenshots. A local build can't use the `ci`
  environment, nor a CI build a `local-*` one. Exact-match passes (an image or text approved in another environment)
  use only current rows: CI approvals on the build's base branch (else the default branch), the default branch's at a
  commit in its history, or the build's own branch's, not superseded, never another branch's.
- **Environments**: `ci`, `local-mac`, `local-linux` (the CLI detects them: a CI provider or `CI=true` means `ci`,
  else the OS; `VISUALCI_ENVIRONMENT` overrides). Only client-made images (screenshots) keep a set per environment;
  documents are rendered on VisualCI's servers and text is the same everywhere, so they share one set
  (environment `""`). A screenshot with no baseline in its own environment compares with the closest one
  (local-linux falls back to ci, then local-mac). One that differs from its own baseline but exactly matches an
  approved image of another environment passes, and records `matched_environment` ("matched local-mac").
- Every review records how it was made (`reviews.source`: `web`, `oauth`, `personal_token`, `project_token`, with
  the OAuth client's name, the agent and the token's name) and an optional `note`, and a baseline points at the review
  that approved it (`baselines.review_id`). Everywhere a review shows (the build's reviews, "approved on main",
  `get_build`, the PR comment, the check summary) it reads "Claude Code for Ada Lovelace", "Ada Lovelace" (the web app)
  or "a project token (CI)" (`domain::reviews::by`): VisualCI is mostly used by agents, so an agent's approval never
  reads as the person's own (Nathan, 2 Dec 2026). In the web app the build page's optional "Why?" field is the note for
  whichever review is made from it (sc-8799).
- Two pull requests that change the same snapshot and merge separately leave an image neither showed. Between merged
  approvals in a build's history the nearer merge wins, and a change whose every region is exactly a region a merged
  PR's build changed and approved (the same box, the same old and new pixels) points at that build
  (`snapshots.matches_build_id`, `domain::matching`, found while processing): "matches PR #8's approved change", a hint
  that approves nothing; `review` with `only: "matching"` approves those (sc-8785).
- A pull request build on top of an unreviewed base-branch build (the base branch's nearest pending build on its
  history, nearer than the approved anchor it's compared with; the default branch's when the named base branch has no
  builds) shows that build's changes again. Those that are exactly that build's unreviewed
  change (the same snapshot and new content) are marked
  (`domain::inherited`, `on_main_unreviewed`) and the build says "N changes are already on main and unreviewed (build
  #X)", linking there. Approval and the check still go by approved baselines (sc-8770).
- Partial approval per snapshot. "Also accept this version" (`variant`) adds the image to the name's variants without replacing the
  baseline. "Always ignore changes in these areas" (`ignore`) stores the diff fingerprint (the map of changed 16 px tiles), so
  a later build that changes exactly those tiles of the same page, and nothing else, passes without review. It keeps
  its page (`page_index`) and the diff it came from (`diff_id`): the settings box its areas on that page's image, and
  an ignored page in a build names it (`ignored_by`) with Remove. Retention keeps that image while the rule stands.
  Right after either action, the toast's Undo (`DELETE` on the same page-action path, `domain::page_undo`) removes what
  it added and puts the page back to changed.
  Both are listed on the project's settings tab, where a member removes one to undo it (`list_page_exceptions`,
  `remove_page_exception` over MCP; sc-11441). Each row keeps the build and snapshot it was made on (`build_id`,
  `snapshot_id`; none on older rows), and its name links there. Remove returns the row sealed with the app's key
  (`laravel::crypt`), and the toast's Undo posts it back to `…/page-exceptions/{kind}/restore`, which re-inserts it as
  it was (id, author, date) within a day, with Remove's permission (sc-11457).
- GitHub App: check run per project and build name, named `VisualCI` (default build name) or `VisualCI: <name>`, so a
  repository with several suites (one project per repository) gets one check each (`pending` while there are unreviewed changes, `success` once approved,
  `failure` if rejected).
- One comment per project and pull request (`forge::pr_comment`, through `Forge::upsert_pr_comment`; the id is in
  `pr_comments`; its Markdown and images are in the `visualci-report` crate, which Local VisualCI's Action shares), edited in place whenever one of its builds changes and only when its text would: each suite's newest
  build with counts, review state, up to four changed snapshots, what was removed, and a link. Each changed page
  shows what changed at a glance (sc-8784, `visualci_report::images`): its diff overlay with each group of changes boxed
  in the region colour, and a before and after close-up of its largest region (enlarged up to 4×, never reduced: a
  region too big shows where it begins), with the full images linked. One region over half the page is content that
  moved (it starts below the top and runs to the bottom of a page at least 400 px tall): only the band where it
  starts is boxed, red only there, and the row says "Content below here moved". They're
  rendered on the blocking pool when the comment is first posted and kept on the diff (`diffs.comment_images`), so
  retention keeps them with its overlay, a project's purge deletes them, and they're made again if retention deleted
  them. A failure to make them sends the comment without them. Links
  are week-long signed URLs, since the forge shows them long after VisualCI could refresh them. `get_snapshot` gives the
  same week-long `embed_url`s, so an agent can put images in its own comment. Without permission to comment (403) it
  logs and waits. The PR-vs-base summary and open threads join it with their stories (sc-8567, sc-8565).
- Retention (`domain::retention`, the daily `retention:prune` task, 90 days): images, PDFs and render rows are
  deleted once nothing needs them. Kept: everything builds from the last 90 days use (and their base builds), the
  newest completed default-branch CI build of each suite, every current baseline (the newest baseline row per name on
  the default branch and on branches with a recent build), the snapshots those compared against, unfinished or recent
  renders, variants, and blobs created in the last 90 days. Build, snapshot, page and diff rows stay, so results and
  diff numbers remain and the images show as deleted. A diff whose overlay was deleted is computed again if the same
  pair comes back.

- Deleting a project (`domain::project_deletion`, admins, at the bottom of its Settings tab with its name typed, or
  with the MCP tool `delete_project` and its full `org/project` name as `confirm`; never a project token):
  `projects.deleted_at` hides it at once. Every lookup for a person, a token or a webhook reads live projects only
  (`Project::live`, or `deleted_at IS NULL` in the SQL): its pages, API and MCP answers are 404s, it's in no list, its
  project tokens don't authenticate (so uploads and new builds are refused), webhooks, the forge sync and the
  membership sync ignore it, and the picker offers its repository again. The slug is unique among live projects only
  (a partial index), so a new project, or the repository picked again, takes it at once. Its checks that would stay in
  progress, and the newest check of each suite on each open pull request (a strict project's failure too: a pull
  request requiring the check could never merge otherwise), are posted again as neutral, "Project deleted"
  (`forge.check`, one job per build); completed checks on older commits stay. Its pull request comments are edited to
  say it was deleted (`forge.pr_comment`, queued, so a refusal never undoes the deletion), and its gallery's cached
  URLs are purged. The purge runs 7 days later: the `projects.purge` job, dispatched with that delay, and the daily
  `projects-purge` sweep behind it (which logs a project whose purge fails and carries on with the rest). It
  deletes the builds (in batches, after unhooking build groups that name them as their source), then the row
  (cascading to baselines, variants, tokens, threads), the renders and diffs no other project uses and nobody made or
  used in the last 24 hours, its downloads' archives, and the blobs nothing names any more (rows and objects, marked
  and deleted under the row's lock as retention does). It isn't one transaction: every step can run again, so a crash
  part-way leaves less to do for the next run, and retention deletes any blobs left orphaned. Each statement deleting
  the project's rows checks it's still past its window, so a purge that finds it restored stops. `/status` reports
  `deleted_project_purge_overdue_seconds`, how far past the 7 days the oldest one is, which alerts past a day. Until the purge, staff restore it with the
  admin MCP server's `restore_project`, refused once the 7 days are over, while a live project has its slug, or when
  another organization has linked its repository; a link through a GitHub installation removed or suspended
  meanwhile is cleared. Credits it used stay counted: `credit_transactions` keep the organization and lose only the
  project.

### Comment threads

Threads pinned to pixels (`domain::comments`, sc-8565): a thread is on one snapshot (name and platform) of a project's
branch, drawn on one build: a point, a box or the whole image of a page's base or head side. Coordinates are pixels of
that image from its top left (the units of `get_snapshot`'s regions), checked against the image's size when the thread
starts. A pin never moves to another build's image, and comments never change what a build is compared with. Newer
builds of the snapshot on the branch list an open thread as a line ("1 open comment on build #3") linking to where it
was drawn, and an open thread still blocks `review` approving the snapshot there (the refusal names the build and the
thread); rejecting still works, and a reject can carry a comment. Resolving it anywhere unblocks it. A comment's author
is a person (the web app) or an agent (MCP, with its client's name, acting for its person or a project token). Replying
reopens a resolved thread. Bodies are Markdown, shown as text in the web app (no HTML from customers is rendered).
`get_build`, `get_snapshot` and `whoami` list open threads with the build each was drawn on.

"Compared with: Previous build" (`Snapshot::review_detail_against`): the snapshot page, and `get_snapshot` with
`against: "previous"` (or an earlier build's number), can compare the new side with the newest earlier build of the
snapshot on the branch instead of the baseline, to check a fix against a comment left there. The previous build's
new-side pins then show on the old side, the image they were drawn on. It's a view: pages are aligned and diffed on
request (diffs cached like any other, no credits), and review, the check and credits always use the baseline.

### Coding agents (MCP)

The server has an MCP endpoint (`/mcp`, Streamable HTTP, project-token auth) for coding agents, which do most of the
fixing: `list_builds`, `get_build` (the changed snapshots), `get_snapshot` (per page: the operation, changed pixels
and regions, the text diff, lines that moved page, and the base, head and diff images as image content) and `review`.
An agent that broke a page looks at the images itself, in the session that broke it.

VisualCI never runs a model (Nathan, 1 Dec 2026: "the whole point is that the AI model under the customer's own
subscription is doing this work already"). It gives the customer's agent the evidence over MCP (regions, crops, text
and JSON diffs, contact sheets), and the build's summary line is computed from the comparison (`app/src/domain/summary.rs`).

## Clients and CI behaviour

- **CLI** `visualci` (Rust, single static binary, Mac and Linux): `visualci upload <dir|files>`,
  `visualci pdf <file.pdf> --name invoice_typical`, `visualci check` (local), `visualci build status`, and
  `visualci approve` for agents with permission.
- **Ruby gem** `visualci` for RSpec: `expect_pdf_to_match_visual(name, pdf_path)` and
  `expect_screenshot_to_match_visual(name, png_or_page)`. It batches snapshots per process and finalizes in an
  `after(:suite)` hook. Shards via `CIRCLE_NODE_INDEX` / `CIRCLE_NODE_TOTAL` and `CIRCLE_WORKFLOW_ID` as the build
  nonce.
- **JS SDK / Playwright fixture** later, with DOM snapshot capture.
- **MCP server** (`/mcp`): list builds, see changed snapshots, look at changed pages (images, regions, text diffs), approve or reject.
- CI modes (per project, overridable per run):
  - `review` (default): the CI step passes; the GitHub check blocks the merge until approved.
  - `strict`: the CI step fails on any unapproved change (for ironpress parity runs, where a change is a bug).
  - `wait`: the CI step polls until a person approves or rejects , with a timeout.
- **Local runs**: `mode=local` (the CLI's default outside CI), with the laptop's environment (`local-mac`,
  `local-linux`) and `{user, machine, dirty}` for the UI. PDFs are rendered on the server, so they match CI. Local
  builds get no GitHub check and never notify. They can be approved: that records baselines for the branch, in the
  build's environment for screenshots and in the shared set for documents and text, so CI on the pushed commit
  matches with no second review. A local build's changes always wait for review, even in a project's first build.
  This replaces `UPDATE_TEST_EXPECTATIONS=1` and the committed `local` images.

## API sketch (REST, JSON, OpenAPI)

```
POST   /v1/builds                         → {build_id, upload_mode}
POST   /v1/builds/:id/snapshots           [{name, kind, sha256, fingerprint?, size, platform?, threshold?, meta}]
                                          → [{name, status: known|upload, upload:{url, fields}}]
POST   /v1/builds/:id/shards/:n/finalize
POST   /v1/builds/:id/finalize
POST   /v1/builds/:id/abort             {message?}: the CI job failed; a receiving build fails (error_code aborted)
GET    /v1/builds/:id                     → state, counts, check status
GET    /v1/builds/:id/snapshots?status=changed
GET    /v1/snapshots/:id/diff             → per page: base, head, overlay, score, text diff
POST   /v1/builds/:id/review              {action: approve|reject, snapshots?: [...]}
POST   /v1/snapshots/:id/variants | /ignore
```

Unknown fields are refused, never ignored: the API's bodies (422 naming the field) and every MCP tool's arguments
(`additionalProperties: false` in the schema, and a refusal that names the argument and lists what the tool takes).
An ignored argument once dropped agents' approval notes without a word (sc-8771). The feedback endpoint stays lenient:
it follows the Standard Support draft, whose newer versions may add fields.

Auth: a project token for CI (write snapshots, read results), GitHub Actions' OIDC ID token, a user session or PAT for
review, and scoped agent tokens for MCP. A fork pull request's run on a public, open-source project's repository has
no secrets: `POST /api/v1/builds/fork` checks the run with GitHub through the App (public repository, an open pull
request from a fork at that commit, the run queued or in progress for it) and answers with a challenge. The run proves
the claim is its own by uploading an artifact named by the challenge's hash (only the run can upload to itself;
listing it needs the App's `actions: read`); the same request with the challenge then gets the build and a `vcf_`
token for that build alone, six hours long (sc-12111). The first proven claim of a run attempt and suite wins (an
atomic cache add); others are refused, the build untouched. The base branch's latest visualci.yml applies, never the
fork's, and a fork's build is never approved by itself, even unchanged. Its snapshots are capped where they're
registered (`fork_uploads::reserve_snapshots`), and it spends only the forks' quarter of the open source pool, one
fork at most a fifth of that, never the organization's credits. First claims are counted per repository and per App
installation before GitHub is asked, so strangers can't spend an installation's API calls.

A GitHub Actions job with `permissions: id-token: write` and no token (sc-12401) sends its OIDC ID token, audience the
API's URL, to `POST /api/v1/builds/oidc` (`forge::github_oidc`). The server checks it RS256-signed by a key in GitHub's
JWKS (cached an hour, fetched again for an unknown `kid` at most once a minute), `iss` GitHub's, `aud` its own, current
and at most 15 minutes old; finds the project by the claim `repository_id` (never the name), and asks GitHub through
the project's App installation for that repository by id, which must be visible with `repository_owner_id` as its
owner, on every request (cached five minutes); takes only `push`, `pull_request`, `merge_group` (on the queue's
`gh-readonly-queue/` branch, which no other event may name), `workflow_dispatch` and `schedule`, the events only writers
or GitHub start; and binds the build to the run: `sha` and the `ref` branch on other events, and on `pull_request`
the number in `ref`, `head_ref`,
`base_ref`, the merge commit's second parent as the commit, and a pull request from the repository itself (both asked
of GitHub through the App). The build is an ordinary build billed to the organization, joined by every job of the run
attempt with the same suite name (nonce `<run_id>-<run_attempt>-<name>`), at most 20 per attempt, and the job gets a
`vco_` token for that build alone (`forge::upload_tokens`, the fork tokens' format with a key of its own), six hours
long. Exchanges are counted per repository an hour. The CLI completes a shallow checkout's history in GitHub Actions
(`git fetch --unshallow` of the commit checked out, never prompting, stopped after two minutes), so
`actions/checkout` needs no `fetch-depth`.

## Access and forges

A **forge** is where a project's repository lives: GitHub and GitLab (gitlab.com and self-managed instances). Other
forges are built only on request (12 Dec 2026). Codeberg and Forgejo (sc-8518) are built, with sign-in off unless
`VISUALCI_FORGEJO_SIGN_IN` is set. `app/src/forge/` is the one
interface the rest of the app uses, with a forge-neutral kind (`ForgeKind::Github`, `ForgeKind::Gitlab`, one variant per
forge) and a module per forge's API, covering:

- **sign-in**: the authorization URL and the code exchange, giving the forge identity, its verified emails and the
  repositories the person can reach with their permission on each;
- **repository permission** for one identity on one repository, from the forge's app or installation credentials;
- **webhooks**: verified endpoints (`/webhooks/github` for the App; `/webhooks/gitlab/<project>` for each GitLab
  project's own hook and secret, acting on that project only, since several organizations may link one repository),
  normalised into merges, installation changes and membership changes;
- **the PR check** (GitHub's check runs; a commit status named `VisualCI` on GitLab: pending, running, success or
  failed, a neutral result counting as success);
- **the repository from CI**: the CLI sends the repository URL its CI names (`GITHUB_SERVER_URL`/`GITHUB_REPOSITORY`,
  `CI_PROJECT_URL`, `BITBUCKET_GIT_HTTP_ORIGIN`, `BUILD_REPOSITORY_URI`, …), and a project with no repository yet is
  linked to it on its first build.

A project links to a forge plus a repository URL (`projects.forge`, `projects.repository_url`,
`projects.forge_installation`), never to a forge-specific field. Linking needs Maintain or Admin on the repository;
`projects.linked_by` records who linked it, and the hourly sync unlinks a project whose linker no longer has it (with a
notice on the project), so nobody keeps posting VisualCI's checks to a repository they've lost. Permission is always
looked up by the person's permanent forge user ID, never a stored login, which can be renamed and taken.

**Onboarding through the GitHub App (sc-9027).** Signing up makes an empty personal organization; installing the GitHub
App maps the installation to an organization, and people pick which repositories become projects. `github_installations` records every installation VisualCI hears of (from a sign-in, which
lists the ones the person can reach into `user_installations`, and from the `installation` webhook: created,
suspended, removed, with removed rows kept so a reinstall finds its organization again). The App's Setup URL,
`GET /github/setup?installation_id=…&state=…` on the app host, maps the installation to an organization: the person's
own account to their personal organization (`users.personal_organization_id`); a GitHub organization to the one it was
set up for before (only its admins add to it), else a new one whose slug is the lowercased login (`<login>-github` when
taken), with the installer as admin and everyone else joining through the hourly sync. Reaching a repository through an
installation proves nothing about its account, so a new claim is checked live before anything is written: the
person's own account, or for a GitHub organization its owner (`GET /orgs/{org}/memberships/{user}`, which needs the
App's Members: read permission) or whoever installed the App there (the `installation` webhook's sender,
`installed_by`); another person's account is refused. The mapping is written only where none exists, so two people
setting it up at once can't both win. The GET sets up only the install this browser started (`/github/install` puts a
`state` in the session and sends it to GitHub); anything else lands on the checklist, where a click sets it up. Setting up makes no projects and takes a few GitHub
calls at most, so it answers at once even for an organization with hundreds of repositories (3 Dec 2026: making a
project per repository inside the request ran past the 30 s limit on DocSpring's 255). It lands on the repository
picker (`/{org}/repositories`), which reads `user_repositories`: every repository each person can reach through each
installation, with their permission, as of their last GitHub sign-in, so it pages and searches with no GitHub call.
The sign-in's callback doesn't list them: it reads who they are (their verified addresses only when no account has
their GitHub account yet; three GitHub calls at most), signs them in and redirects, and a queued job on the `sign-in`
queue (`SyncGithubAccess`, which workers take first and one worker takes alone) lists their installations and
repositories with the token kept from the sign-in, records them in one statement each, and fires `SignedIn` for their
memberships (4 Dec 2026: listing them in the callback took 6.3 s). What the previous sign-in listed stays until then.
`users.github_sync_*` says how it's going: the picker and the checklist show the repositories loading (`sync`), with a
retry when it failed or took over 90 s (`POST /api/ui/github/sync`, or a new sign-in when the token has expired), and
`/github/setup` back from a sign-in waits on a page that reloads itself until the listing has found the installation.
`/status` reports `oldest_sign_in_sync_seconds`, and the callback logs `sign-in callback` with its time and calls. The repositories they pick (Maintain or Admin, not archived, at most 500 at a time) become
a `repository_imports` row and a queued job (`ImportRepositories`) links them one by one through the usual link checks,
saving progress after each; the picker shows it, and `/status` reports `stalled_repository_import_seconds`. Nothing
becomes a project on its own: repositories added to an installation later wait in the picker too. The checklist (`install_github_app`, `connect_agent`, `add_to_ci`, `review_changes`: the coding agent comes before CI because it adds VisualCI to CI, from a prompt the step pre-fills for the project) offers
installations the person can reach that aren't set up yet (`POST /api/ui/installations/{id}/setup`). It shows until
it's complete (a build approved); an admin can hide it or show it again at any time, complete or not, from the
organization's page or its settings (`organizations.setup_shown`: `NULL` until an admin chooses, then `true` or
`false`), and a complete one shows every step ticked.

**A public App: bounded work for strangers (sc-9144, sc-9124).** Anyone can install the GitHub App, so its webhook
must stay cheap when strangers' installations flood it. `/webhooks/github` refuses a missing or malformed
`X-Hub-Signature-256` before reading the body and a wrong one before parsing it, so neither touches the database; a
body holds a megabyte of a 100 MB per-process budget for each megabyte as it arrives, must arrive at 1 MB/s after 5
seconds' grace. A request from outside GitHub's hook addresses (`GET /meta`, read within five minutes of starting and
hourly after; `/status` reports `github_hook_addresses_seconds`) is refused (403) before its body is read, so a client
of an attacker's own can't stall the budget, as is one with two `X-Forwarded-For` lines; only when the list is missing
or over a day old, or a proxy in front isn't trusted (a private or loopback `request.ip()`, which logs an error), is it
read instead, within an 8 MB budget of its own and at most 2 MB a sender. gitlab.com's deliveries are held to its
published addresses the same way (`VISUALCI_GITLAB_HOOK_ADDRESSES`), after the project's secret is checked; another
GitLab's never are. A forge whose last full hour refused five deliveries that looked real (this App's id, a UUID
delivery id and an event it receives, or a project's secret) from one /24 or /48 and accepted none has probably moved
its addresses: `/status` names it in `webhook_addresses_suspect` (`forge::webhook_senders`). A
delivery's installation is
*unclaimed*, *free* (set up for an organization on the free plan, which anyone can make, or only linked to projects) or
*paid* (set up for an organization on a paid plan: only that organization decides). Deliveries are counted in the cache store (`VISUALCI_GITHUB_WEBHOOKS_*`): a paid installation against its own
count only (600 a minute), a free one against its own (120) and the shared total, an unclaimed one against its own (60),
all unclaimed together (600) and the total; a delivery refused by a later count gets the earlier ones back, and one
whose counts can't be read is never accepted outright. GitHub never redelivers on its own, so a claimed installation's
delivery over its limit is never refused: it's kept in `deferred_webhooks` (its signature already checked), and while
an installation has deliveries kept its new ones join them, so they're acted on in order by `DrainDeferredWebhooks`
(queued when one is kept, and every minute), at the allowed rate, each held for the run acting on it so two runs never
act on one twice (each hold counts as an attempt; 5 at most). What's kept is capped per installation (50 MB paid, 5 MB
free), for free installations together (50 MB) and in total (500 MB), counted in `deferred_webhook_bytes` so keeping
one locks only its installation's row; past a cap a paid installation's delivery is answered 503, which GitHub logs as
failed and the redelivery check sends again, and a free one's 507, which it doesn't. `/status` reports
`oldest_deferred_webhook_seconds`. Every ten minutes the App's delivery log (`GET /app/hook/deliveries`) is read back
to the last run's mark (a run stopping at its 100-page cap goes on from its cursor next time; the mark moves only once a
scan has reached the old one), and each failed delivery is recorded in `webhook_redeliveries`, which runs drain for
claimed installations: paid first, oldest first, 10 per installation and 50 a run. A free installation keeps at most
100 failed deliveries waiting (the rest are given up at once, with an error in the log), and its 507s (its own store
at its cap) aren't redelivered at all; an installation set up for a free organization but with a paid organization's
projects linked through it keeps its free limits, but answers 503 past its cap (redelivered), has its failures asked
for first and isn't held to the 100; one whose redelivery fails too is
asked for again with a doubling backoff and given up with an error after 5 tries. Its heartbeat
(`VISUALCI_WEBHOOK_REDELIVERY_HEARTBEAT_URL`) fails while runs stop at the cap. Claimed installations' deliveries are acted on once per `X-GitHub-Delivery` (`webhook_deliveries_seen`,
three days; claimed `processing` with a random owner token before it's acted on, `done` after, let go by its owner when that
fails, and taken over when a claim is still processing two minutes on (the drain acts on one for at most 90 s); another delivery of one being acted on gets a 409). An unclaimed installation's delivery over its limit is dropped with a 202 and logged; its `installation`
deliveries count only in the total, so a flood can't drop the one that lets someone set it up. Unclaimed installations'
membership changes recheck nobody, an installation delivery looks up all its repositories in one query and asks GitHub
whether the installation exists only when a project would change, so a stranger's deliveries queue no job, make no
GitHub call and write nothing but their installation's row. Membership changes queue people in `access_rechecks` for
one debounced `RecheckAccess` run (30 s after the last delivery, at most 2 minutes after the first); `/status` reports
`oldest_access_recheck_seconds`, and the hourly sync clears the queue too. Installation tokens are cached (encrypted)
until five minutes before GitHub's expiry and forgotten on a 401.

Every request's GitHub calls are counted (`forge::calls`): a fixed budget per route (5; 1 for a sign-in's callback; more
for linking a repository), logged per request, and under
`APP_ENV=testing` a request over budget answers 500, so a handler that loops over a GitHub list fails CI; queued jobs
count their own and stop at page caps (a sign-in's listing reads at most 20 pages of repositories, 10 per
installation: the first page of each installation, then the pages their totals need in installation order, four calls
at a time, so the person waits about three calls, not twenty; 4 Dec 2026, five calls one after another took 6.5 s). The picker answers each installation's `listed` and `total`; for an installation
the sign-in didn't list completely, its search asks GitHub once as the person (`search/repositories` scoped to the
account, with the GitHub token kept encrypted from their sign-in, which reaches only what both they and the App can; 30
searches a minute per person) and records what it finds in `user_repositories`. Repository picks go up to 500 at once,
500 an hour per person and 2,000 a day per organization (checked and recorded under per-person and per-organization
locks; a refusal says when to try again), and `ImportRepositories` makes 20 projects a run, 15 s apart, while the
person is still an admin. Anonymous OAuth client registrations are limited per address
and redirect URI host (50 a day per IPv4 address or IPv6 /64 for one host, 60 across hosts and 3 different hosts per
address, three times the 60 per IPv6 /48); a registration whose every redirect host is one known platform's (`VISUALCI_OAUTH_PLATFORM_REDIRECT_HOSTS`:
claude.ai, claude.com, chatgpt.com), whose users register from the platform's shared addresses, gets 2,000 a day per
address from the platform's published egress ranges (Anthropic's a dated constant from its docs that a test makes us
re-verify every 90 days; OpenAI's machine-readable list read daily (entries broader than an IPv4 /16 or IPv6 /32 skipped; none left counts as a failed read), with the last good copy kept and a heartbeat), and
from any other address a share (500 a day) of one pool per platform for all such addresses (2,000 a day), outside the
per-address limits. `/status` reports `oauth_registrations_refused_last_hour`, each platform's unverified pool used
today and the age of OpenAI's list and by a cap on clients that never connected
(20,000), past which the oldest over a day old are deleted, and a ceiling (150,000) past which the oldest go whatever
their age (`VISUALCI_OAUTH_UNUSED_CLIENTS*`); sign-ins are limited to 60 a minute per address; and `/status` reuses its
numbers for 10 seconds per process (never more than a minute old), and a failure for 2.

**GitLab.** GitLab is parked in app/ (sign-in and the bot's token are read, the rest of this is the design to finish).
GitLab has no app installations, so VisualCI acts through a bot user on gitlab.com (`@visualci`, its
personal access token in `VISUALCI_GITLAB_BOT_TOKEN`). A project's `forge_installation` is `bot` once the bot is a
member: a Developer can post the commit status and the merge request note (one per MR, edited in place) and check
people's access (`/projects/:id/members/all/:user_id`, inherited group access included); a Maintainer also lets
VisualCI add the project's webhook. GitLab sends a hook's secret as a plain `X-Gitlab-Token`, so each project has its
own (`secrets::webhook_secret`: an HMAC of the project's ID under `VISUALCI_SECRETS_KEY`, stored nowhere); a delivery
is accepted only with the secret of a project linked to the repository it names, which records `forge_webhook_at`
(the project page shows the hook as working, or the URL and secret to add by hand, with "Set it up for me" for a
Maintainer bot). The hourly sync adds missing hooks once the bot can, and fails its heartbeat 30 days before the bot's
token expires. Sign-in uses VisualCI's OAuth application (`read_user read_api`): the confirmed primary email counts as
verified, and `/projects?membership=true` gives each project's access level. Access levels map onto the same
permissions: Owner → admin, Maintainer → maintain, Developer → write, Reporter → read; Guests and Planners get nothing,
since they can't read a private project's code. Group membership webhooks are a Premium feature on gitlab.com, so
GitLab access changes reach VisualCI through sign-in and the hourly sync. Repository URLs: gitlab.com projects with
nested groups (`group/sub/project`).

**Self-managed GitLab** (not in app/ yet, sc-8634). An organization's admin adds its instance: the base URL (at
the root of its host) and an OAuth application made there, whose secret is stored encrypted (`secrets::encrypt`:
AES-256-GCM under a key derived from `VISUALCI_SECRETS_KEY`, which lives only in 1Password). People sign in at
`/auth/gitlab-<instance id>` (its callback is `/auth/gitlab-<instance id>/callback`); their identity records its site
(the instance's base URL; '' for github.com and gitlab.com), since user IDs and logins repeat across instances, and
invitations by login are for github.com and gitlab.com only. A project there links with an access token its admin
pastes (a project or group access token with `api` and Developer, or Maintainer so VisualCI adds its webhook), stored
encrypted in `projects.forge_token_enc` with installation `token`; every call for it goes through
`Forge::for_project`, which builds the instance's forge with that token. Sign-in and the hourly sync (which goes
through each instance too) change memberships only in organizations without this forge's projects on another site,
so gitlab.com and an instance never undo each other's grants; an organization with projects on both keeps the higher
role either gives until the next sign-in. Webhooks work as on gitlab.com, and `/webhooks/gitlab/<project>` needs no
GitLab configured. An instance's URL must be a name, not an address, and VisualCI calls it only at public addresses,
with no redirects and limits on time and size (`forge::outbound`). Instances at a relative URL root (`https://example.com/gitlab`) aren't supported.

**People.** A user has one or more forge identities (`identities`: forge, the forge's user ID, login). Signing in with
a forge finds the user by that identity, else by any of its verified emails, else creates one. Signing in with another
forge identity while signed in links it to the same user. Accounts come only from a forge sign-in: there are no
passwords. A self-managed GitLab instance is added by an organization's admin and says what it likes about its
accounts, so its emails are never trusted (they don't find an account, become a new account's address or accept an
invitation), and a new identity from one is never linked to whoever is signed in. On GitHub, a person counts for a
repository only as a collaborator: GitHub reports `read` on a public repository for anyone at all.

**Roles.** An organization member is `admin` (settings, projects, tokens, billing, members), `member` (everything a
build needs: uploads, review and approval) or `read` (sees builds and snapshots, changes nothing). Each membership
records its **source**:

- `github`, `gitlab` (one per forge): derived from repository permission, kept in step with the forge. A person's role is the
  highest their permission gives them on any repository the organization's projects link to: admin or maintain →
  admin, write → member, triage or read → read. GitHub organization members get whatever their base permission
  gives, and owners are admins of every repository, so membership of the GitHub organization that installed the App
  carries over without a separate rule. Losing every such permission removes the membership.
- `invite`: an admin invited them by email or forge login (for people the forge doesn't cover, or organizations with
  no linked repository). An invitation waits for its invitee to accept or decline it in the app, whether or not they
  have an account (`invitations.for_user_id` records the account once known); they're emailed either way. Members'
  email addresses are shown to admins only.
- `staff`: DocSpring support added them.
- `created`: they made the organization.

Forge-derived rows never overwrite the other sources: someone invited or added by staff keeps that role.

**Organization settings** (`/<org>/settings`): every member reads them, admins change them. The display name (the
slug never changes); the setup checklist shown or hidden; members (invite, change a role, remove: never the last
admin, never a forge-derived membership); the GitHub App's installations with a link to manage each on GitHub; the
settings a new project starts with (`organizations.project_threshold` and `project_comment_when_unchanged`, copied
when the project is made; existing projects keep their own); the billing email (admins); and leaving
(`POST /api/ui/orgs/{org}/leave`), refused for the person's own organization, for a forge-derived membership (it would
come back at the next sign-in) and for the last admin. Deleting an organization stays with staff
(the `org:delete` console command, which refuses one with projects or billing history). Project slugs can't take the
organization's own pages (`billing`, `repositories`, `settings`).

**Keeping in step.** A sign-in recomputes the person's forge memberships from what the forge says they can reach
(GitHub: the user's App installations and their repositories' permissions). The forge's webhooks recompute the
people they name (GitHub: `member`, `membership`, `organization`, `team`), and the hourly forge sync (`app/src/forge/sync.rs`) rechecks
every forge-derived membership through the installation (GitHub's collaborator permission endpoint), so access lost
without a webhook goes within the hour. Each row records `synced_at`; `/status` reports the oldest as
`oldest_forge_sync_seconds`, which the uptime check alerts on.

- A repository belongs to one organization; several of its projects may link it. Links match by the forge's permanent
  repository ID (`projects.repository_id`, from the forge at link time and filled in by the hourly sync for older
  links), so a renamed or transferred repository stays linked and a new one that takes its old name doesn't. Calls to
  GitHub about a linked repository (checks, comments, branches, collaborators, licence) go to
  `/repositories/{id}/...`, not `/repos/{owner}/{name}/...`, whose old name GitHub answers with a 301 that checks and
  comments (sent by the `outbound` client, which follows no redirects) don't survive. The stored URL follows the name: a repository's `renamed`/`transferred` delivery, the
  `installation_target` `renamed` delivery when the account the App is installed on changes its login (an
  organization's rename sends nothing per repository), and the hourly sync, which reads each repository's name by its
  ID anyway, for any delivery that was missed. An account rename is applied only when GitHub says the account has
  that name now (a late redelivery of an older rename changes nothing); the installation's login then becomes GitHub's,
  and URLs move from both the delivery's old login and the one VisualCI had (a missed or out-of-order delivery). A
  repository's rename moves only the links through the installation that sent it. The sync follows a repository only
  through an installation that can list its collaborators, replaces a URL only if it's unchanged since the run read
  it, and treats a repository whose collaborators answer 404 or 403 "Resource not accessible by integration" as unseen
  (its links are unlinked). A rate limit's answer (a 429, or a primary or secondary limit's 403) defers the run; any
  other 403 fails it without unlinking anyone. A link
  from a second organization is refused, naming the one that has it; a maintainer of the repository (checked live)
  can move it (`move_link`), which unlinks the other organization's projects with a notice and emails their admins
  (sc-8728).

### Who approves in a project (sc-10232)

Roles come from the forge or an invitation; a project then narrows who reviews it. `projects.approvers_mode` is
`except` (the default: every member with Write or Admin, minus the project's `approval_rules` with `list = 'blocked'`)
or `only` (only `list = 'approvers'`: people, or GitHub teams checked live with the project's installation). Each mode
keeps its own list. The rules apply to admins too, since GitHub's Maintain makes an admin; staff on `/mcp/admin` are
the only exception. `domain::approvers::may_review` is the one check, called by the web app's review and page actions,
MCP `review` and `review_page`, and (as `still_approves`, without GitHub calls) carried approvals; a refusal names who
can approve. Admins change the rules (`domain::approver_lists`): a change that leaves nobody able to approve is
refused, each change is recorded in `approval_audit`, and each person whose ability changed gets an
`approval_changed` email. The rules are keyed by project and user, never by membership, so a forge sync can't undo
them. Project tokens are upload-only unless `tokens_can_approve` is on (off by default; the migration kept it on for
projects whose token approved in the 30 days before).

## Public galleries

A project can publish screenshots (`gallery` groups of snapshot globs in visualci.yml; `domain::gallery`). What's
published is decided from the newest completed CI build of each suite on the default branch: its file names the
groups, and each screenshot's approved state there (`baselines::resolve` for a build just after it, so what the next
default-branch build would compare with) is the image served. A pending or rejected change keeps the old image: a
review is the publish step. Only images from the `ci` environment are published.

- **Titles** (`gallery.entries`, `domain::gallery_titles`): a title and a description per screenshot, by its name or
  the longest matching glob, go on each manifest item (and into a version's items when it's released). The libraries
  title, caption and write alt text from them, making a title from the name only when there's none. A build that sends
  a screenshot the gallery publishes with no title gets a warning listing it, or with `gallery.strict` fails as a whole
  (`gallery_untitled`), once its uploads are confirmed.
- **URLs:** one per published snapshot, `/g/<org>/<project>/<name>.<ext>` on the app host (`@<platform>` before the
  extension when the name is published on more than one platform), serving the stored image as it is, and a manifest
  at `/g/<org>/<project>/gallery.json`. A query string redirects (301, cached for a day) to the same URL without it, so a cache-buster or tracking parameter works and costs nothing. No variants, resizing or conversion on request: anything else is a 404 (`no-store`, never cached, so a screenshot
  published later shows up at once), so nobody can make VisualCI do (and bill) work for junk URLs.
- **Thumbnails** (sc-9484, `domain::gallery_thumbs`): each published screenshot wider than 640 px, other than a `-2x`
  copy, gets a 640 px lossy WebP at `<name>.thumb.webp`; a narrower PNG of 16 KiB or more gets a WebP at its own size when that's at most
  three quarters of its bytes (a phone's full-page PNG shrinks to about a third), made once per screenshot and project in the background (the
  `gallery.thumbs` job, after a default-branch CI build changes, or when a request finds one missing) and stored as a
  blob a `gallery_thumbnails` row keeps. The same job deletes the row and blob when the screenshot leaves the gallery
  or the gallery is turned off; retention and project deletion leave a blob a row names alone. Only published
  screenshots get one. The manifest lists it (read fresh, not with the cached gallery) with every item's `bytes`.
- **PDFs** (sc-8888, `domain::gallery_documents`): a group with `pdfs: true` also publishes the PDFs (`document`
  snapshots) its globs match, off by default so an existing glob never publishes a project's PDFs. Each is
  `<name>.pdf`, served as a download (`Content-Disposition: attachment`; inline, a browser's viewer would run the PDF
  on the app's origin), and its pages are `<name>/page-<n>.png`, the approved version's own render (its renderer and
  DPI), so publishing draws nothing. They're in each group's `documents`, apart from `items`, so libraries that draw
  every item as an image never see one, and versions don't freeze them. A PDF whose render isn't done, or whose file
  would take an image's path, is left out. Each file served costs a credit like an image.
- **Where an image came from** (sc-10006): an item's `since` is when its image first appeared, the snapshot that added
  it or changed it to these bytes, found back through the `unchanged` snapshots of the builds that kept it
  (`base_snapshot_id`). A project whose builds are public (`projects.public`, the check the build pages make) also
  gets that snapshot's page as the item's `snapshot` link, for the gallery's New badge. A private project's manifest
  has nothing about builds at all: no link, number or ID, since even a build number tells outsiders about its
  activity. Making a project public or private purges its manifest.
- **Caching:** `public, max-age=300, s-maxage=86400`, with a Cloudflare Cache Rule for `app.visualci.com/g/` and
  Tiered Cache. Every change to a default-branch CI build (`events.rs`) queues the `purge_gallery` job,
  which purges exactly the URLs of the screenshots it changed, added or removed, and the manifest (Cloudflare's API,
  30 URLs a call). Turning a gallery off purges everything it published.
- **Cost:** each image the origin sends with a 200 costs its organization a credit (`credit_transactions.kind =
  gallery`); 304s, 404s and the manifest are free. Serving never stops when the organization is out of credits:
  breaking a customer's page is worse. A per-address limit (120 a minute per web process) keeps the URLs from being
  free image hosting.
- **Renderers for sites** (`clients/gallery/`, epic sc-9295): one screenshots page from a manifest on any site. The
  pairing of names into screens (theme, size, 2x copies), the defaults and the HTML are a contract
  (`clients/gallery/contract/SPEC.md`) with golden fixtures, so the browser library (`js/`, which also hydrates
  markup a server rendered) and the server renderers (Astro, Ruby, Python, Rust) emit the same markup byte for byte.
  A renderer that fetches the manifest fails when it can't read it or it shows nothing: a site's build fails rather
  than shipping an empty gallery.

## Multi-tenancy and security

- Blobs, renders and diffs are deduplicated globally by SHA256, as Argos does.
- Customer documents are untrusted input: they're parsed and rendered only on the render node, under gVisor, with
  no network. The renderer computes a PDF's fingerprint in the same sandbox and reports it with the pages
  (client-side hashing is for the client's own files). Each claimed render gets its own token (its uploads and completion need it), the engines run with a
  cleared environment, the download is capped as it streams, and a pixel budget is checked before drawing: at most
  110 megapixels a page, 2,500 a document and 2,000 pages at the job's DPI (`visualci-renderer`'s `budget`, sc-8726).
- Its own namespace, default-deny NetworkPolicies, its own CNPG cluster and R2 bucket (the cluster's per-product rules).
- Retention per plan, deletion of an organization's data on request, an audit log of approvals.
- DocSpring's fixtures stay synthetic or blank templates someone has checked (spec/pdf_integration/AGENTS.md rules).

## Agent skills

One skill per CI provider and test tool, plus setup, review, local runs and visualci.yml, each generated from its docs
page (`frontend/scripts/skills.mjs`, checked in CI). They're published four ways: `plugin/` is a Claude
Code and Cursor plugin with the MCP server (the repository is its marketplace and a Gemini CLI extension),
`npx skills add` reads `plugin/skills/` or visualci.com's `/.well-known/agent-skills/`
index, llms.txt lists them, and the MCP server's `get_skill` returns them.

## Admin tools

DocSpring's own ops agents (triage, support) work on customers' issues through a staff-only MCP endpoint,
`mcp.visualci.com/mcp/admin` (`app/src/mcp/admin.rs`), never through the regular `/mcp`.

- Staff are users with `users.staff` (`user:set-staff`). The OAuth server has two resources, `<mcp url>/mcp` and
  `<mcp url>/mcp/admin`, each advertising only its own scope (`mcp`, `admin`), so clients never ask everyone for
  admin. The consent step (`app/src/auth/oauth.rs`, `consent_scopes`) decides what's granted whatever a client asked
  for: `admin` alone on the admin resource and only for staff (anyone else gets a refusal page), `mcp` alone on
  `/mcp`. The endpoint takes only an OAuth token for its own resource with the `admin` scope, for someone who is
  still staff (a 403 once they aren't). Personal and project tokens don't open it: they get a 401 saying so.
- Tools: feedback (`list_feedback`, `get_feedback`), users and organizations with billing (`find_user`, `find_org`,
  `get_org`), projects across every organization by forge, visibility, open source status, repository and last build
  (`list_projects`), recent failures (`recent_failures`), emails (`list_emails`), the sign-up waitlist (`list_waitlist`:
  newest first, whether each person has signed up since, filtered by `signed_up` and `query`; the `/staff` page shows
  its counts and latest 20), and the regular build and snapshot tools
  for any organization (`get_project`, `list_builds`, `get_build`, `get_snapshot`, `snapshot_history`, where staff
  act as an admin of every organization). Writes are few and need a `reason`: `set_plan`, `mark_feedback_handled`,
  `rerun_build` (a build stuck processing), `abort_build` (stops a receiving or processing build, such as one that
  keeps killing workers: it fails with `stopped`), `retolerate_build` (builds still waiting for a review, settled again
  against today's `max_changed` from their stored diffs), `resolve_email` (retry or dismiss a failed one),
  `set_open_source_withdrawn`, `set_credit_override` (an organization's credit override, Billing) and
  `restore_project` (a deleted project, before its purge), and `recheck_project` (asks GitHub or gitlab.com about a
  project's repository now; there's no tool that makes a project public, since its visibility follows the repository's).
- Production logs (`logs`, `domain::logs`): one request's lines (its `x-request-id`) or one build's, never a browse, from
  the last hour by default and at most a day, with a `reason`. The app's web pods reach Loki only through a proxy in
  the cluster that answers GET queries from VisualCI's own tenant. The app's query also pins `namespace="visualci"`.
  Lines are masked before they're returned (`domain::log_redaction`: webhook URLs whole, tokens of every kind, JWTs,
  credential headers and settings, URL query strings, the last part of IP addresses, emails as user ids). They need
  `LOG_FORMAT=json`, and the build processing job adds `build_id` to its lines' context.
  Nothing deletes data or moves money (deleting an
  organization is left to a person, with `org:delete`).
- Every call is written to `admin_audit` (user, OAuth app, agent, tool, arguments, reason, outcome). Customer-written
  content comes back under `untrusted_customer_data`, or after a note saying it's untrusted.
- In Executor it's its own app, `visualci-admin`, connected once by Nathan and given only to ops agents.

## Billing

- Prepaid credits that renew automatically (CircleCI-style), Stripe Checkout and Billing, and a
  double-entry ledger (reuse the design from DocSpring's billing).
- Charged: renders (per page or snapshot, by renderer: Chromium costs more than a rasterizer), diffs
  and storage over the included amount. Free: hash hits, unchanged snapshots and the API calls themselves. So the
  pitch is "you pay when something changed", which the hash-first design makes affordable. A PDF drawn again only
  because VisualCI's renderer version changed is free too (`renders.renderer_update`, sc-10019): a head PDF the project
  already had drawn by an older version with the same engine and DPI (`processing::queue_render`), and a base redrawn
  to match its head (`redraw_as`). The credit history lists those pages as "renderer update, not charged". A new or
  changed PDF, and a redraw for the project's own engine or DPI change, are charged.
- A free monthly allowance for small and open-source projects. Prices to be set once real render costs on the
  cluster are measured.
- Stripe (VisualCI's own account; `app/src/billing/`): Team ($29/month) and the credit pack ($15) are Products
  and Prices, created on first use (fixed product IDs, prices found by lookup key), with the tax code for SaaS for business use. Every payment has an invoice: the subscription invoices itself
  (flexible billing mode), pack Checkout creates one, and an automatic reload is an invoice finalized and paid
  off-session. Stripe Tax is on for all of them, with billing addresses and tax IDs collected; it adds tax only where
  VisualCI registers, and threshold monitoring says when. The customer portal (its own configuration) updates the
  card, address and tax ID, lists invoices and cancels at the end of the period. A failed payment (a declined
  reload, `invoice.payment_failed`, a past-due subscription) shows on the billing page and pauses automatic reloads
  until an owner saves the reload limit again; a declined reload's invoice is voided, so nothing retries it.
  Webhook events arrive in any order and are retried for days: an organization applies a subscription event only if
  it's newer than the last one applied (`organizations.stripe_event_at`) and about its own subscription; a second
  Team subscription (two checkout tabs) becomes a billing problem, not the plan. A purchase's credits are added once
  per reference (a unique index), even when a reload and its `invoice.paid` race.
- Running low and out (`app/src/billing/listeners.rs`, `reload.rs`; sc-9146). Billing listens to the domain's credit
  events: after a build spends (`CreditsSpent`), the 80% and 95% emails (once each a month) and an automatic pack if
  the credits left are under the line; before a build is stopped (`CreditsRanOut`), an automatic pack; after
  (`BuildStoppedForCredits`), the out-of-credits email (once a month, with a link that starts a pack's Checkout).
  Automatic packs are off until an admin turns them on and picks a monthly limit: nothing is charged without that
  choice. A reload is claimed on the organization's row (`reload_started_at`), so two builds buy one pack. A build
  that runs out part-way stops between batches of snapshots (`processing::CREDIT_CHECK_EVERY`) or render waits,
  having charged what it did. On Free, what a build uses past the allowance is forgiven (never a negative balance
  taken out of a later pack); on Team the next pack pays it. A subscription Stripe gives up on (`unpaid`,
  `incomplete_expired`, `canceled`) moves the organization to Free; `unpaid` keeps the subscription, so paying the
  invoice brings Team back.
- Credit overrides (`app/src/domain/credit_overrides.rs`): staff raise an organization's monthly credits, until a date or with
  no end date, such as a big open source project that needs more than the 1,000,000 open source pool. The override replaces the
  plan's monthly allowance (never lowering it) and nothing else: the open source pool still comes first and pack
  credits last. It applies through its `until` date (UTC, inclusive), or until staff change it when it has none, and
  is read whenever the allowance is, so the day after its date, the organization is back on its plan's allowance with nothing to run; credits already used that month still
  count. Staff set it through the admin MCP server or `org:set-credits`, with a reason; each change writes a
  `credit_override_audit` row (who, when, the allowance before and after, the reason). The billing page shows only its
  public `label` ("Open source sponsorship: 3,000,000 a month until 1 Jun 2027, then 25,000."), never the reason. A
  week before a dated one ends, `credits:override-reminders` (daily, its own heartbeat) emails the organization's admins, once
  per end date.

## Stack and hosting

- Backend: **Laravel Rust + Postgres** (app/; its own CNPG cluster: one instance, WAL and base backups to its own R2
  bucket), with Laravel Rust's database queue, cache and sessions in the same Postgres. One image runs the web
  server (`serve`), the worker (`queue:work`), the scheduler (`schedule:work`) and the migrations (`migrate --force`).
- Configuration (sc-9026): every server setting is a `VISUALCI_` environment variable, declared once in
  `app/src/config.rs` as a typed struct (`crates/envschema`'s derive): its description, type, default, and whether
  it's required, required in production or secret. The framework's and the OAuth server's variables keep their own
  names and are described there too. From that one schema: the app refuses to boot listing every missing or invalid
  setting, logs its settings with secrets masked, warns about `VISUALCI_` variables nothing reads (naming the closest
  known one), and the docs page `self-hosting/environment-variables` and `app/.env.example` are generated (a test
  fails when they differ).
- Frontend: React + TanStack (Router, Query), from the original note, in `frontend`: app/ serves its build as
  `public/`, and visualci.com is its static build.
- Live updates (sc-8897): Postgres LISTEN/NOTIFY on one channel (`app/src/live.rs`), with no WebSockets and no
  broadcaster service. A change notifies a topic (`build:42`, `project:7`: `BuildChanged`, a new build, a build
  starting to process or making progress) and each web process passes it on to its server-sent event streams
  (`app/src/http/live.rs`): the project and build pages (`/api/ui/live/...`, which say "read again") and the CLI's
  `--wait` (`/api/v1/live/builds/{id}`, which carries the build). Every stream starts with a `snapshot`, so a reconnection
  or a late start never waits for the next change. Streams authorize with the same `Principal` as the API and MCP, are
  capped per principal, per build and per process (`VISUALCI_LIVE_*`, a 429 past them), hold no database connection
  while idle, and end after 30 minutes so access is checked again. The pages poll and the CLI polls whenever there's no
  stream. LISTEN needs a direct or session-mode connection to Postgres, not a transaction-mode PgBouncer. Behind
  Envoy, the `/api/ui/live` and `/api/v1/live` prefixes need a route without a response timeout.
- Workers: app/'s queue worker (diffs) on products-1, and the renderer images (PDFBox/mutool, Chromium) on render-1 with
  gVisor.
- Storage: R2 bucket `visualci` in the DocSpring Products account, presigned uploads straight from CI.
- Hosts: `visualci.com` (landing page, docs, llms.txt, install.sh) is a static site, a Cloudflare Worker with static
  assets (`frontend/site`), deployed by CI. `app.visualci.com` (the web app and sign-in; the session cookie is
  host-only there), `api.visualci.com` (`/api/v1`, the CLI's default) and `mcp.visualci.com` (`/mcp`) go through the
  `products-cluster` tunnel (DocSpring Products account) → Contour → visualci, one app that routes by `Host`
  (`app/src/http/hosts.rs`). Each host serves only its own paths; anything else is a 404. Signed out, the app's `/`
  goes to `/login` and every other page shows its own sign-in, each coming back where it was: the app never sends
  anyone to the site, except signing out.
- The pages find the hosts in meta tags (`visualci-site-url` and the rest): app/ writes them into the app's
  page from `VISUALCI_*_URL` (`app/src/http/app_shell.rs`), and the build into the site's pages
  (`frontend/scripts/hosts.mjs`). With no tags (one host, self-hosted) one origin serves everything.
- Journeys (`scripts/journeys/run.sh`, CI's `journeys` job): production's configuration on four `.test` hosts behind
  Caddy with TLS, database sessions, and a GitHub stub (`GITHUB_URL`, refused outside testing and local), clicked
  through in a browser: signing in from the site, "Open app", signing out, returning to a page after sign-in, MCP on
  its own host, and the waitlist. Each step's screenshot is the `journeys` build ("VisualCI: journeys" check),
  named `<journey>/<step>` with no running number, so a new step renames no other shot; a journey that names a step
  twice fails. Every
  sign-in bug of 3 Dec 2026 got through because the tests ran on one host with memory sessions and the development
  sign-in.
- Deploys: GitOps (ArgoCD) from the cluster's infra repo, images on ghcr.
- Monitoring: health checks on the web and API, a worker heartbeat that checks work is being done (the oldest queued
  job's age, the last completed render), and alerts on queue depth. An agent listens for the alerts and fixes them.
- Open source: the server and clients in one public repo, all under Apache-2.0 (Nathan, 30 Nov 2026). FSL was the
  plan, but software like this can be rebuilt in days now, so a licence that forbids competing hosted services
  protects nothing. The hosted version at visualci.com is what's paid for.

## Rollout for DocSpring

1. **Fingerprint library + CLI + PDF renderer**: check that the fingerprint is stable over two runs of every PDF
   acceptance test (including combining_pdfs).
2. **Server MVP**: builds, snapshots, render cache, exact diff, baselines on main, the web review UI, the GitHub
   check. Import the 179 `ci` expected images as main's baseline (PDFBox at 140 dpi, so they match).
3. **DocSpring PDF acceptance tests on it**: the Ruby gem replaces `compare_pages!`. Run both side by side for a week,
   then delete the committed PNGs, the `local` copies, the Redis comparison cache and the CircleCI artifact
   download scripts.
4. **Page design library spec and ironpress parity** (`strict` mode). Page alignment and text diffs land here.
5. **Browser screenshots**: DOM snapshots for the visual forms and signature request specs. Client images for the
   iOS simulator.
6. **Public launch**: landing page, docs, billing, the free allowance, a Talira listing, and an MCP server.

## Open questions

1. Keep PDFBox at 140 dpi as DocSpring's renderer (the baselines carry over), or move to a higher dpi or pdfium while
   re-baselining anyway?
2. Should `wait` mode (CI blocks until approval) be in the MVP, or come after `review` and `strict`?
4. Repo location: a new `visualci` repo under the DocSpring GitHub org, or a separate org for the products?

