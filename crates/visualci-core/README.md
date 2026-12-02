# visualci-core

The comparison code of [VisualCI](https://visualci.com), visual regression testing for PDFs, screenshots and snapshot
files. The VisualCI server and CLI run this crate, so a comparison made with it locally matches the server's exactly.

- `diff`: the image diff, `vci-diff-1` (exact, or a perceptual colour threshold that can skip anti-aliased pixels),
  with the changed pixels, their regions and an overlay image.
- `image_hash`: content fingerprints for images.
- `pdf` (feature `pdf`): fingerprints for PDFs and their pages.
- `align`: matching a document's pages between two versions (inserted, removed and moved pages).
- `snapshot_text` and `adapters`: normalized diffs for text, JSON and HTML snapshots, and parsers for test frameworks'
  snapshot files (Jest, Vitest, insta, syrupy, rspec-snapshot).
- `config` (feature `config`): visualci.yml and its JSON Schema.

```toml
[dependencies]
# Only the image diff, fingerprints and text snapshots:
visualci-core = { version = "0.2", default-features = false }
```

Licensed under Apache-2.0.
