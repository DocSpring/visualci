# snapshot-diff

Normalized diffs for text snapshots: plain text, JSON, HTML and serialized component trees. Snapshot tests compare a
value with the one saved last time; this crate makes that comparison ignore what doesn't matter and say clearly what
does.

- **Normalization:** JSON with sorted keys and two-space indents, HTML with sorted attributes and collapsed whitespace,
  text with normalized line endings. A change in key order, attribute order or whitespace isn't a change.
- **Ignore rules:** JSON paths (`$.generated_at`, `$.items[*].id`, `$..request_id`) and regular expressions whose values
  are replaced with `[ignored]` before comparing, for timestamps, IDs and other values that change on every run.
- **JSON changes by path:** `items[3].price: 10 → 12`, `items[4]: added`.
- **Unified diffs** of the normalized text, for a failing test's message.

```rust
use snapshot_diff::{normalize, unified, Format, IgnoreRules};

let rules = IgnoreRules { json_paths: vec!["$.created_at".into()], ..Default::default() }.compile().unwrap();
let base = normalize(Format::Json, r#"{"total": 65, "created_at": "2026-01-01"}"#, &rules);
let head = normalize(Format::Json, r#"{"created_at": "2026-12-02", "total": 71}"#, &rules);
println!("{}", unified(&base.text, &head.text, 3));
```

The `schemars` feature derives `JsonSchema` for `IgnoreRules`, for configuration files that embed the rules.

Used by [VisualCI](https://visualci.com). For image diffs, see [blazediff](https://crates.io/crates/blazediff).

Licensed under Apache-2.0.
