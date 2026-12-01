//! One integration-test binary for the whole suite (ADR-687): every suite
//! module compiles into this single target so incremental test builds pay one
//! link instead of fifteen. Run it with `cargo test --test all`.

mod common;
mod suite;
