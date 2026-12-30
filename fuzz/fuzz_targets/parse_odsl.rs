#![no_main]

//! Real cargo-fuzz target for the ODSL parser pipeline (roadmap Phase 0.4).
//!
//! Spec acceptance criterion (docs/spec.md, Level 4, Test Strategy §2,
//! Property-Based Testing): "The `pest` parser must never panic on malformed
//! input." Arbitrary bytes are fed through the same pipeline as `odsl build`
//! — parse, then on success validate, format and lockfile-project — so any
//! panic anywhere in the compiler front-end is a findable, reproducible bug.
//!
//! Run locally (nightly toolchain is pinned in `fuzz/rust-toolchain.toml`):
//!
//! ```sh
//! cargo +nightly fuzz run parse_odsl -- -max_len=4096
//! ```
//!
//! Found crashes land in `fuzz/artifacts/`; once fixed, copy the input into
//! `fuzz/corpus/parse_odsl/` so `crates/odsl-parser/tests/fuzz_regression.rs`
//! keeps it covered on stable CI.

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    // ODSL source is UTF-8; non-UTF-8 input is uninteresting for the parser
    // and is skipped, exactly as `std::fs::read_to_string` would reject it.
    let Ok(src) = std::str::from_utf8(data) else {
        return;
    };
    let Ok(ast) = odsl_parser::parse_and_resolve(src) else {
        // Malformed input must fail cleanly with an error, never a panic.
        return;
    };
    // Successful parses must survive the rest of the front-end pipeline:
    // validation against a real target, deterministic formatting, and the
    // lockfile projection that migrations diff against.
    let _ = odsl_core::Validator::validate(&ast, Some(odsl_core::Target::SeaOrmSqlite));
    let _ = odsl_core::formatter::format_ast(&ast);
    let _ = odsl_core::Lockfile::from_ast(&ast);
});
