//! Fuzz-regression replay for the committed seed corpus.
//!
//! This is the stable-toolchain evidence attached to the real cargo-fuzz
//! target in `fuzz/fuzz_targets/parse_odsl.rs` (roadmap Phase 0.4): the same
//! pipeline (parse → validate → format → lockfile) is replayed over every
//! committed corpus input on stable Rust, so a crash found by fuzzing becomes
//! a regression file here and CI fails without needing nightly.
//!
//! The spec pins the behaviour: "The `pest` parser must never panic on
//! malformed input" (docs/spec.md, Level 4, Test Strategy §2, Property-Based
//! Testing; roadmap Phase 0.4 "cargo-fuzz target").

use odsl_core::formatter::format_ast;
use odsl_core::lockfile::Lockfile;
use odsl_core::{Target, Validator};
use odsl_parser::parse_and_resolve;
use std::path::PathBuf;

/// Directory holding the committed seed corpus for the `parse_odsl` fuzz
/// target (`fuzz/corpus/parse_odsl`).
fn corpus_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/corpus/parse_odsl")
}

/// Every corpus file must survive the exact pipeline the fuzz target runs:
/// parsing may legitimately fail, but nothing may panic, and a successful
/// parse must survive validation, formatting and lockfile projection.
fn replay(seed: &std::fs::DirEntry) {
    let path = seed.path();
    let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    // The fuzz target ignores non-UTF-8 input; mirror that so binary corpus
    // entries exercise the same visible behaviour.
    let Ok(src) = std::str::from_utf8(&bytes) else {
        return;
    };
    match parse_and_resolve(src) {
        // Malformed input must be a clean error, never a panic.
        Err(_) => {}
        // Successful parses must survive the rest of the compiler pipeline.
        Ok(ast) => {
            let _ = Validator::validate(&ast, Some(Target::SeaOrmSqlite));
            let _ = format_ast(&ast);
            let _ = Lockfile::from_ast(&ast);
        }
    }
}

#[test]
fn seed_corpus_exists_and_is_non_empty() {
    let dir = corpus_dir();
    let seeds: Vec<_> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("seed corpus {} must exist: {e}", dir.display()))
        .collect::<Result<_, _>>()
        .expect("seed corpus entries readable");
    assert!(
        !seeds.is_empty(),
        "seed corpus {} is empty: fuzz target has no committed starting inputs",
        dir.display()
    );
}

#[test]
fn seed_corpus_replays_without_panicking() {
    let dir = corpus_dir();
    let mut seeds: Vec<_> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("seed corpus {} must exist: {e}", dir.display()))
        .collect::<Result<_, _>>()
        .expect("seed corpus entries readable");
    seeds.sort_by_key(|e| e.file_name());
    for seed in &seeds {
        replay(seed);
    }
}
