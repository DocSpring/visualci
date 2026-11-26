# PDF fingerprint stability (26 Nov 2026)

DocSpring's `spec/pdf_integration` suite (CI's image, `scripts/ci/ci_docker`, docspring main 7f31c2333a) was run twice
and every generated PDF kept (98 per run). `visualci compare-runs run1 run2`:

| Result | PDFs |
|---|---|
| Identical bytes | 60 |
| Different bytes, same fingerprint | 37 |
| Different fingerprint | 1 |

The 37 include all four PDFBox merges from `combining_pdfs_spec.rb` (`combined_pdf_*`, whose SHA-256 check is commented
out because "the PDF keeps changing"), every Chrome HTML template, and acroform fills. Every PDF parsed: none fell back
to a byte hash.

The one difference isn't instability: `language_tests` is in `pdf_acceptance_tests.yml` twice (as an acceptance test
and as a processing test), both write `spec/artifacts/language_tests.pdf`, and RSpec's random order decided which of the
two documents survived each run.
