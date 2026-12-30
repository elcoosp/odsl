# Fuzzing the ODSL parser

Real `cargo-fuzz` targets for the ODSL compiler front-end (roadmap Phase 0.4,
spec `docs/spec.md` Level 4 "Property-Based Testing": the parser must never
panic on malformed input). The targets live in their own cargo workspace so
the nightly-only `libfuzzer-sys` dependency never touches the main workspace's
stable toolchain.

## Targets

| Target       | Pipeline exercised                                                              |
| ------------ | ------------------------------------------------------------------------------- |
| `parse_odsl` | `parse_and_resolve` → `Validator::validate` → `format_ast` → `Lockfile::from_ast` |

A panic anywhere in that pipeline — not only in the parser — is a findable
bug: successful parses must survive validation, deterministic formatting and
the lockfile projection that migrations diff against.

## Running

```sh
cd fuzz
cargo fuzz run parse_odsl -- -max_len=4096
```

`rust-toolchain.toml` pins `nightly`, which `cargo-fuzz` requires (`cargo
install cargo-fuzz` if it is missing). Useful extra flags:

```sh
# Short CI-style smoke run.
cargo fuzz run parse_odsl -- -max_total_time=60 -max_len=4096 -rss_limit_mb=2560
# Pick a single committed seed.
cargo fuzz run parse_odsl fuzz/corpus/parse_odsl/basic_user.odsl
```

## Corpus policy

`corpus/parse_odsl/` is committed: it is the seed corpus for fresh runs *and*
the regression corpus for stable CI. Crashing inputs found by fuzzing land in
`fuzz/artifacts/`; once fixed, copy the input into `corpus/parse_odsl/` so
`crates/odsl-parser/tests/fuzz_regression.rs` replays it on stable Rust in
every `cargo test --workspace` run — no nightly needed to keep a regression
covered.
