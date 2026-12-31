# Changelog

All notable changes to ODSL are documented here. The format is based on
[Keep a Changelog](https://keepachangelog.com/) and the project adheres to
[Semantic Versioning](https://semver.org/). The lockfile format (`odsl.lock`)
is part of the public contract: breaking it requires a MAJOR version bump and a
migration guide.

## [Unreleased]

### Added
- **LSP lint diagnostics** — `odsl lsp` now runs the same lint engine as
  `odsl lint` over every opened/changed document (after parse + validation
  pass) and publishes each finding as a diagnostic: source `odsl-lint`, the
  stable rule id (`missing-timestamps`, `model-naming`, …) as the diagnostic
  `code`, the LSP severity matching the rule severity, and a range on the
  offending declaration's line. A workspace `.odsl-lint.toml` discovered at
  `initialize` (workspace folder root) overrides severities exactly like the
  CLI resolves it, so editor squiggles and `odsl lint` agree.
- **LSP go-to-definition for `-relation` / `-m2m` / `-through`** — jumping
  from a field now covers every reference form: `author User.id` refs (as
  before), `-relation Post` (stored as `relation:Post`), `-m2m Tag` (target
  kept on the field) and the `-through Join` join model; a field pointing at
  several models returns a full location list (relation target first, then
  the join model).
- **VS Code extension ↔ `odsl lsp` integration (roadmap Phase 3.x)** — the
  extension now spawns the real `odsl lsp` binary over stdio through
  `vscode-languageclient` (previously highlighting-only): diagnostics, hover
  (Rust type + SQL column), go-to-definition for relation references and
  document formatting in every `.odsl` editor window. `odsl.server.path`
  resolves the CLI (default PATH, absolute, or workspace-root-relative so a
  project can pin `bin/odsl`); when the server cannot start the extension
  degrades to highlighting with a visible warning.
- **LSP `textDocument/formatting`** — `odsl lsp` implements formatting with
  the exact `odsl fmt` engine (parse → validate → `format_ast`), returned as
  a full-document replace edit; a schema that does not compile is refused
  with a request error instead of emitting code from an invalid AST.
- **LSP `exit` handling** — `odsl lsp` now terminates cleanly (exit code 0)
  on the LSP `exit` notification; previously the process blocked on stdin EOF
  after shutdown.
- **cargo-fuzz target `parse_odsl`** (roadmap Phase 0.4) — the parser front-end
  is now fuzzed end-to-end: arbitrary bytes go through
  `parse_and_resolve` → `Validator::validate` → `format_ast` →
  `Lockfile::from_ast`, so a panic anywhere in the pipeline is findable. The
  `fuzz/` crate is a nightly-only workspace excluded from the stable build
  (see `fuzz/README.md`); CI smoke-runs the target for 60s per push, and the
  committed seed corpus in `fuzz/corpus/parse_odsl/` is replayed on stable by
  `crates/odsl-parser/tests/fuzz_regression.rs`.
- **`odsl new <name>`** (roadmap Phase 3.x) — scaffolds a new project
  directory with a starter `schema.odsl` template (two related models), the
  matching deterministic `odsl.lock` baseline and a `.gitignore`; the
  scaffolded project passes `odsl migrate plan` and `odsl build` on day one.
- **crates.io publish readiness** (roadmap Phase 3.x) — every publishable
  workspace crate now carries a `description`, the workspace `repository`
  points at the real GitHub repo, intra-workspace dependencies declare
  explicit versions (required by `cargo package`), and a tag-triggered
  `.github/workflows/release.yml` packages (`cargo package --workspace
  --no-verify`) and publishes all crates in dependency order.
- **VS Code extension** (roadmap Phase 3.x) — `editors/vscode-odsl/` ships a
  TextMate grammar for `.odsl` (models, fields, intent flags, strings, doc
  comments, imports); CI validates its JSON manifests.
- **MCP `lint` tool** — the `odsl-mcp` server now exposes a `lint` tool that runs
  the schema lint rules and returns structured findings (rule id, severity,
  message) so agents can fix them directly. (Previously advertised but missing.)
- **MCP `migrate_preview` tool** — a read-only tool that diffs a schema against an
  optional current lockfile and returns the migration plan plus up/down SQL, so an
  agent can safely review a proposed schema change before it is applied.
- **`schema_matches_strict`** on `Ast` — like `schema_matches` but also compares
  column type keywords, so a silent type change (e.g. `int` → `bigint`) surfaces
  as drift instead of being masked by the structural-only comparison. Wired into
  `odsl migrate test` as a non-fatal warning.
- New `odsl lint`, `odsl erd`, and `odsl migrate test` commands documented in the
  README, plus DBML ERD output (`--format dbml`).

### Fixed
- **Docs drift:** `adr/ADR-003.md` cited a non-existent `odsl migrate preview`
  subcommand; the real command is `odsl migrate plan`. The migration guide and
  getting-started guide passed `--db-url` to `odsl migrate create`, which clap
  rejects (`create` diffs against `odsl.lock` and writes migration files
  offline; only `migrate up` / `migrate test` take a database URL). Both now
  show the real commands.
- **Docs drift:** `docs/migration-guide.md` still said the Drizzle converter
  was "on the roadmap (Phase 3.5)"; `odsl convert --direction from-drizzle` /
  `to-drizzle` has been implemented since Phase 1.8. The guide now documents
  the real commands.
- Removed an unjustified `#[allow(unused_imports)]` in
  `crates/odsl-adapter/src/mongo.rs` (dead `use crate::naming as _naming;`).
- **Migration rollback gaps (data-loss risk).** `down_sql` no longer returns `None`
  for `DropModel`/`DropField` or comment-only guards for `AlterField`. The down of
  every op is now the real inverse DDL, sourced from the prior lockfile:
  - `DropModel` down recreates the table from the prior lockfile.
  - `DropField` down re-adds the column (including SQLite rebuild) from the prior lockfile.
  - `AlterField` down restores the prior column type / nullability / uniqueness
    (real `ALTER COLUMN` DDL on Postgres/MySQL; SQLite rebuild).

### Changed
- **Clippy pedantic is now a hard gate.** Every member of the clippy
  `pedantic` group (verified against `cargo clippy -- -W help`, clippy 1.101)
  is enforced as `warn` from the root `[workspace.lints.clippy]` table —
  listed member-by-member because cargo emits `[lints]` flags
  reverse-alphabetically and a group flag would re-warn members whose `allow`
  sorts before it. The 39 lints allowed repo-wide each carry a rationale
  comment in the root `Cargo.toml`; all inline `#[allow]` /
  `#![allow(clippy::result_large_err)]` attributes (17) were removed from
  source. The CI `clippy` job now runs `--all-features` against the same
  table.
- **CI coverage.** The `test` job now runs the full `cargo test --workspace`
  (unit + every `tests/` integration suite — parser, fuzz-regression corpus
  replay, CLI end-to-end) instead of `--lib`-only, installing `sqlite3` for
  the live-SQLite adapter tests; the fuzz/README.md claim that the corpus is
  "replayed on stable in every `cargo test --workspace` run" is now true in CI
  as well. A new `extension` job compiles the TypeScript sources, runs the
  Node test suite (server-path resolution) and smoke-tests a **real** `odsl
  lsp` stdio session (initialize → diagnostics → formatting → shutdown →
  exit); both are wired into `ci-gate`.
- **Manifest hygiene.** Every workspace crate now inherits `rust-version`
  (MSRV actually enforced per-crate) and the unused `sea-orm-migration`
  workspace dependency is gone — both previously emitted unused-manifest
  warnings on every build.
- `LintRule::as_str()` is now public (stable kebab-case identifiers such as
  `missing-timestamps`), used by the MCP `lint` tool output.
- **Modularity (internal).** The `odsl-cli` binary is split from a single
  1,600-line `main.rs` into focused modules (`project`, `build`, `scaffold`,
  `convert`, `migrate`, `quality`); the CLI argument model and dispatch stay in
  `main.rs`. No behavioural changes.
- **DRY (internal).** Identifier-naming helpers now live only in
  `odsl-core::naming`: `to_snake`, `to_snake_plural` and the newly added
  `to_pascal_case` (also re-exported by `odsl-codegen` for compatibility).
  Private duplicates in the SeaORM, MongoDB, TypeScript and tRPC renderers were
  removed. `Lockfile::empty()` replaces the hand-rolled empty-lockfile
  literals — including the last one in the `odsl-mcp` `migrate_preview` tool —
  and the CLI shares `load_project`, `confirm_destructive`, `history_entries`
  and `new_runtime` helpers instead of repeating the load/lockfile,
  destructive-guard, DB-history and runtime boilerplate. The Drizzle renderer
  deliberately keeps its camelCase-aware `to_snake` (documented). No
  behavioural changes.

## [0.1.0] - initial release
- Core parser, validator, and codegen crates (SeaORM, Mongo, TypeScript, GraphQL,
  OpenAPI, JSON Schema, Zod/Valibot/TypeBox, tRPC), live DB adapters, LSP, and MCP.
- Deterministic lockfiles and auto-diffed migrations.
