//! The Cairn compiler.
//!
//! `parity/golden.sha256` is the frozen oracle: it was captured once from the retired Python
//! reference and is now asserted only against this binary. The crate keeps one module per stage
//! so every stage can be checked against the same contract: `codes`, `diagnostics`, `values` and
//! `version` are leaves; `syntax`, `lexer` and `parser` build on them; `sema`, `machine`,
//! `generator`, `optimize`, `pe` and `cli` complete the pipeline.

pub mod builder;
pub mod cache;
pub mod codegen;
pub mod capabilities;
pub mod certify;
pub mod cli;
pub mod codes;
pub mod debug_map;
pub mod diagnostics;
pub mod format;
pub mod dump;
pub mod elf;
pub mod generator;
pub mod image;
pub mod lexer;
pub mod listing;
pub mod lsp;
pub mod machine;
pub mod manifest;
pub mod optimize;
pub mod package;
pub mod pe;
pub mod parallel;
pub mod pipeline;
pub mod parser;
pub mod runtime;
pub mod sema;
pub mod spec;
pub mod syntax;
pub mod target;
pub mod testrunner;
pub mod values;
pub mod verify;
pub mod version;
