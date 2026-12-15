---
name: visualci-pdfs
description: "Compares PDFs a test suite generates (Ruby, Node, Python or anything else), and its Word, Excel and PowerPoint files, with VisualCI, page by page in one pinned renderer: uploading them, fingerprints, checking fingerprints are stable, and reading page, text and moved-line changes. Use when a project generates PDFs (invoices, reports, statements, labels) or Word, Excel or PowerPoint documents, and the user wants them checked for visual changes. Not for screenshots."
license: Apache-2.0
metadata:
  docs: https://visualci.com/docs/pdfs.md
---

<!-- Generated from frontend/content/docs/pdfs.md by frontend/scripts/skills.mjs. Edit the page. -->

# PDFs

Send the PDFs your tests generate:

```sh
visualci upload spec/artifacts/pdfs
```

Any test that writes PDFs to a directory works. With the `visualci` gem, RSpec compares each one in the example that made it ([RSpec](https://visualci.com/docs/screenshots/rspec.md)):

```ruby
expect_pdf_to_match_visual('invoice_typical', pdf_path)
```

In Node or Python, write the PDFs to one directory during the tests, named for what they show (`tmp/pdfs/invoice_typical.pdf`), then upload it:

```sh
export VISUALCI_BUILD_ID=$(visualci build create)
npm test            # or: pytest
visualci upload tmp/pdfs
visualci build finalize
```

## One renderer for every run

A Mac and a Linux CI machine rasterize the same PDF differently. So VisualCI renders PDFs itself, with one pinned renderer and its fonts, in a Linux image on its servers. A run on a laptop and a run in CI get the same pixels and the same baseline.

Each project picks:

- the renderer: `pdfbox` (the default) or `mutool`;
- the resolution: 36 to 600 dpi.

Both are on the project's **Settings** tab, or `update_project` over MCP. `--engine pdfbox|mutool` overrides the renderer for some uploads. The renderers run sandboxed, with no network access.

Documents are compared exactly by default: any changed pixel is a change.

## Word, Excel and PowerPoint

`visualci upload` sends Office documents too: DOCX, XLSX and PPTX, and the OpenDocument files ODT, ODS and ODP. VisualCI converts each one to a PDF with a pinned LibreOffice, in the same sandboxed renderer. Then it compares that PDF like any other, page by page, with a text diff. A spreadsheet's pages are what it would print.

LibreOffice lays out a document much as Word, Excel or PowerPoint would, but not always line for line. A font it doesn't have, or a page break, can land somewhere else. Both sides of a comparison are drawn by the same LibreOffice, so a change in your document still shows up as one.

The CLI fingerprints an Office document by its contents. It leaves out what every save rewrites: when the file was saved, by whom, its preview picture, and the random IDs LibreOffice gives a deck's slide-number fields and a document's editing session. So a document your tests write again unchanged isn't uploaded or converted again. The CLI leaves out the LibreOffice IDs from version 0.2.103.

Macros never run, and links to other files are never updated. LibreOffice has no network, so nothing a document links to on the web is fetched. A local run (`visualci verify`) leaves Office documents out and says so: only VisualCI's renderer converts them.

## Fingerprints

Before uploading, the CLI fingerprints each PDF by its content: the drawing operations on each page, its text (invisible text too, such as a scan's OCR layer), the fonts and images it embeds, its page sizes and rotation, and its visible annotations and form fields. The fingerprint leaves out creation dates, document IDs and producer strings, so a regenerated PDF with the same content still matches, and nothing is uploaded, rendered or diffed.

Images are sent by their file's hash alone. A PDF's bytes change on every run, so it keeps its fingerprint: without it, every PDF would be uploaded every run.

Each page is fingerprinted too, so pages are matched by content instead of by position. A document that gains a page shows one inserted page, not every later page changed.

`visualci compare-runs <dir1> <dir2>` checks that your PDFs' fingerprints are stable: run your tests twice, then compare the two output directories. It exits 1 when a fingerprint differs, which usually means the PDF draws something that changes on every run, such as the current time.

To look at a PDF's pages offline, `visualci render <pdf> --out <dir>` draws them as PNGs with MuPDF's `mutool`, using the arguments VisualCI's renderer uses, and `visualci diff <base> <head>` compares two of them (it exits 1 when they differ). Pages compare only with pages drawn by the same engine at the same version and dpi, so for a comparison with your project's baselines, use `visualci check`.

A difference you can't see, such as different OCR text, changes the fingerprint too, so `compare-runs` reports it. When VisualCI renders the PDF and finds the page's pixels identical but its text changed, the page is a change, and the snapshot waits for review like any other.

`get_snapshot` shows such a page as `op: changed` and `state: changed` with no pixel diff, only its text diff, and the web app labels it "text changed". A page whose PDF changed while its pixels and text stayed the same is unchanged, and `get_snapshot` shows it as `op: unchanged`.

Embedded fonts count apart from what changes from run to run without changing the font: the random tag a subsetter puts before its name (`ABCDEF+`), and the time it stamps into each font it saves (the `head` table's modification time and the checksums that follow from it).

When `compare-runs` reports PDFs that draw the same but whose embedded fonts still differ, the generator is writing something else that changes into its fonts: set `SOURCE_DATE_EPOCH` (for example `SOURCE_DATE_EPOCH=0`) when you generate them. WeasyPrint, fpdf2 and other tools that subset fonts with fontTools honour it, and so do many other generators for their creation dates.

A date, a time or an object's address that the PDF itself prints differs on every run, and no fingerprint can leave it out. Mask it with `pdf_text_patterns` in an ignore rule ([Masking text on PDF pages](https://visualci.com/docs/reference/config.md#masking-text-on-pdf-pages)): wherever matching text is drawn, the page's pixels aren't compared.

A page VisualCI marks flaky or unstable has something like this in it: see [When a change is flaky or unstable](https://visualci.com/docs/screenshots/deterministic.md#when-a-change-is-flaky-or-unstable).

## What a change looks like

For each changed page, `get_snapshot` (and the web app) shows:

- the base, head and diff images, with changed regions boxed;
- the page's text diff: the renderer extracts each page's text;
- lines that moved to another page, the usual sign of a page-break bug;
- content that moved up or down the page, outlined in green with how far it moved ("↑ 23.4 px"). A PDF's text moves by points, which is rarely a whole number of pixels, and VisualCI still finds it. Anything inside the block that also changed is boxed;
- inserted and removed pages, next to an empty slot on the other side.

## When the code under test crashes

A test that crashes doesn't write its PDF, and a snapshot that isn't sent shows as removed. Report the crash under the snapshot's own name instead, with what went wrong:

```sh
visualci fail invoices/acme --message "AttributeError: 'NoneType' object has no attribute 'total'"
```

The build then shows `invoices/acme` as **failed**, with your message beside the last approved version, and the build fails with "1 snapshot failed", as it does for a PDF that never arrived. The last approved version stays the baseline: once the test is fixed, its PDF is compared with that. `--message-file` reads a stack trace from a file. A test helper that writes a manifest adds `{"name": "invoices/acme", "error": "..."}` with no `path`.

## Two PDFs, once

To compare two PDFs without setting anything up, [Compare two PDFs](https://visualci.com/tools/compare-pdfs/) runs the same comparison in your browser, and the files are never uploaded.

This skill is the page https://visualci.com/docs/pdfs.md. All of VisualCI's documentation: https://visualci.com/llms.txt
