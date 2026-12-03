# envschema-derive

The `#[derive(Settings)]` macro for [envschema](https://crates.io/crates/envschema): typed settings read from prefixed
environment variables, with one schema for loading, checks, secret masking, warnings about unknown variables and
generated docs.

Don't depend on this crate directly: envschema re-exports the derive as `envschema::Settings`, and the code it
generates refers to `::envschema`. The attributes are documented there, in
[envschema's README](https://github.com/DocSpring/visualci/blob/main/crates/envschema/README.md) and
[on docs.rs](https://docs.rs/envschema).

MSRV: Rust 1.88. Licensed under Apache-2.0.
