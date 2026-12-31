//! ODSL Language Server.
//!
//! A real LSP implementation built on `async-lsp` (0.2, omni-trait API). It
//! parses and validates ODSL documents whenever they are opened or changed and
//! publishes `Diagnostic`s for every parse/validation error via
//! `textDocument/publishDiagnostics`.
//!
//! Diagnostics are produced by reusing the exact same pipeline as the CLI:
//! `odsl_parser::parse` then `odsl_core::Validator::validate`. This guarantees
//! that editor squiggles match `odsl build` / `odsl migrate` exactly.

use async_lsp::lsp_types::{
    self, Diagnostic, DidChangeTextDocumentParams, DidOpenTextDocumentParams,
    DocumentFormattingParams, GotoDefinitionParams, GotoDefinitionResponse, Hover, HoverContents,
    HoverParams, HoverProviderCapability, InitializeParams, InitializeResult, Location,
    MarkupContent, MarkupKind, PublishDiagnosticsParams, ServerCapabilities,
    TextDocumentSyncCapability, TextDocumentSyncKind, TextEdit, Url, WorkspaceFolder,
};
use async_lsp::{
    ClientSocket, LanguageClient, LanguageServer, MainLoop, ResponseError, router::Router,
};
use futures::future::BoxFuture;
use odsl_core::lint::{LintConfig, Linter, Severity as LintSeverity};
use odsl_core::validator::{Validator, field_reference};
use odsl_parser::parse;
use std::collections::HashMap;
use std::ops::ControlFlow;

/// Source tag for lint diagnostics, distinct from the compiler's `odsl`
/// parse/validate diagnostics (mirrors the MCP `lint` tool output).
const LINT_SOURCE: &str = "odsl-lint";

/// Shared server state: the latest text of each open document plus the
/// resolved lint configuration.
pub struct Backend {
    client: ClientSocket,
    /// uri -> current document text.
    docs: HashMap<String, String>,
    /// Effective per-rule lint severities. Defaults on construction; a
    /// workspace `.odsl-lint.toml` discovered during `initialize` overrides
    /// them — the same file `odsl lint` reads.
    lint_config: LintConfig,
}

impl Default for Backend {
    fn default() -> Self {
        Self {
            client: ClientSocket::new_closed(),
            docs: HashMap::new(),
            lint_config: LintConfig::default(),
        }
    }
}

impl Backend {
    /// Build a backend wired to the peer client socket.
    pub fn new(client: ClientSocket) -> Self {
        Self {
            client,
            docs: HashMap::new(),
            lint_config: LintConfig::default(),
        }
    }

    /// Resolve the lint configuration the same way `odsl lint` does: a
    /// `.odsl-lint.toml` in the opened workspace root overrides the built-in
    /// defaults; missing/invalid files fall back to defaults.
    fn lint_config_from_root(params: &InitializeParams) -> LintConfig {
        let root: Option<&Url> = params
            .workspace_folders
            .as_ref()
            .and_then(|folders| folders.first())
            .map(|WorkspaceFolder { uri, .. }| uri);
        root.and_then(|uri| uri.to_file_path().ok())
            .map(|root| LintConfig::from_file(&root.join(".odsl-lint.toml")))
            .unwrap_or_default()
    }

    /// Parse + validate `text` and return LSP diagnostics, reusing the compiler
    /// pipeline so editor feedback matches the CLI, then run the schema lint
    /// rules (`odsl lint` engine) over the same AST.
    fn diagnostics_for(&self, text: &str) -> Vec<Diagnostic> {
        Self::diagnostics_for_with_config(text, &self.lint_config)
    }

    /// Core diagnostic pipeline with an explicit lint configuration.
    fn diagnostics_for_with_config(text: &str, lint_config: &LintConfig) -> Vec<Diagnostic> {
        let mut diags = Vec::new();

        let ast = match parse(text) {
            Ok(ast) => ast,
            Err(e) => {
                diags.push(Diagnostic {
                    range: lsp_types::Range::default(),
                    severity: Some(lsp_types::DiagnosticSeverity::ERROR),
                    source: Some("odsl".into()),
                    message: format!("parse error: {e}"),
                    ..Default::default()
                });
                return diags;
            }
        };

        if let Err(err) = Validator::validate(&ast, None) {
            diags.push(Diagnostic {
                range: lsp_types::Range::default(),
                severity: Some(lsp_types::DiagnosticSeverity::ERROR),
                source: Some("odsl".into()),
                message: format!("{err}"),
                ..Default::default()
            });
            return diags;
        }

        // The schema compiles; surface schema-quality findings from the same
        // lint engine `odsl lint` runs. Each finding carries the stable rule
        // id as the diagnostic `code` and a range spanning the offending line.
        for finding in Linter::new(lint_config.clone()).lint(&ast) {
            diags.push(Diagnostic {
                range: line_range(text, finding.line),
                severity: Some(lsp_severity(finding.severity)),
                code: Some(lsp_types::NumberOrString::String(
                    finding.rule.as_str().into(),
                )),
                source: Some(LINT_SOURCE.into()),
                message: finding.message,
                ..Default::default()
            });
        }
        diags
    }

    /// Publish diagnostics for `uri` given its current `text`.
    fn publish(&mut self, uri: lsp_types::Url, text: &str) {
        let diagnostics = self.diagnostics_for(text);
        let _ = self.client.publish_diagnostics(PublishDiagnosticsParams {
            uri,
            version: None,
            diagnostics,
        });
    }

    /// If a field's type is a `Reference` to another model, return the name of
    /// Canonical layout for `src`, as one full-document [`TextEdit`].
    ///
    /// Runs the exact same pipeline as `odsl fmt` (parse → validate →
    /// `odsl_core::formatter::format_ast`, with no target-specific validation
    /// because the editor user has not picked a backend), so the editor and the
    /// CLI always agree on what the canonical form looks like. A schema that
    /// does not compile must not be re-emitted: the error is returned to the
    /// client as a request error instead.
    fn format_text(src: &str) -> Result<Vec<TextEdit>, ResponseError> {
        let ast = parse(src).map_err(|e| {
            ResponseError::new(async_lsp::ErrorCode::INVALID_PARAMS, format!("{e}"))
        })?;
        Validator::validate(&ast, None).map_err(|e| {
            ResponseError::new(async_lsp::ErrorCode::INVALID_PARAMS, format!("{e}"))
        })?;
        let formatted = odsl_core::formatter::format_ast(&ast);
        // Full-document replace: the range spans the entire current text.
        let last_line = src.lines().count().saturating_sub(1) as u32;
        let last_char = src.lines().last().map_or(0, |l| l.chars().count()) as u32;
        Ok(vec![TextEdit {
            range: lsp_types::Range {
                start: lsp_types::Position {
                    line: 0,
                    character: 0,
                },
                end: lsp_types::Position {
                    line: last_line,
                    character: last_char,
                },
            },
            new_text: formatted,
        }])
    }

    /// Every model this field points at, in declaration-relevant order — the
    /// go-to-definition targets. Covers the plain `author User.id` reference,
    /// `-relation Post` (stored as `relation:Post` in the type keyword),
    /// `-m2m Tag` (target kept in `m2m_target`) and the `-through Join` join
    /// model. Duplicates are collapsed while preserving order.
    fn definition_targets(field: &odsl_core::Field) -> Vec<String> {
        let mut targets = Vec::new();
        if let Some(r) = field_reference(field) {
            targets.push(r.model);
        }
        if let Some(t) = &field.m2m_target {
            targets.push(t.clone());
        }
        if let Some(t) = &field.through_model {
            targets.push(t.clone());
        }
        targets.dedup();
        targets
    }

    /// Build a Markdown hover describing a field: its inferred Rust type and the
    /// SQL column definition it will generate.
    fn hover_for_field(field: &odsl_core::Field) -> String {
        let rust_ty = rust_type_name(field);
        let sql_def = sql_column_definition(field);
        format!(
            "**`{}`** → `{}`\n\n```sql\n{}\n```",
            field.name, rust_ty, sql_def
        )
    }
}

/// Infer the Rust type for a field (mirrors the SeaORM codegen mapping).
fn rust_type_name(field: &odsl_core::Field) -> String {
    if field.has(odsl_core::Intent::Virtual) {
        return "⚠ virtual (not stored)".to_string();
    }
    let base = match &field.ty {
        odsl_core::FieldType::Scalar(s) => match s {
            odsl_core::ScalarType::String => "String",
            odsl_core::ScalarType::Int => "i32",
            odsl_core::ScalarType::BigInt => "i64",
            odsl_core::ScalarType::Float => "f64",
            odsl_core::ScalarType::Bool => "bool",
            odsl_core::ScalarType::DateTime => "chrono::DateTime<Utc>",
            odsl_core::ScalarType::Date => "chrono::NaiveDate",
            odsl_core::ScalarType::Uuid => "Uuid",
            odsl_core::ScalarType::Json => "Json",
            odsl_core::ScalarType::Binary => "Vec<u8>",
            odsl_core::ScalarType::Decimal => "Decimal",
        }
        .to_string(),
        odsl_core::FieldType::Ref(r) => format!("{}", r),
        odsl_core::FieldType::InferredRef(s) => s.clone(),
    };
    if field.has(odsl_core::Intent::Null) {
        format!("Option<{base}>")
    } else {
        base
    }
}

/// Infer the SQL column definition a field will produce (used for hover).
fn sql_column_definition(field: &odsl_core::Field) -> String {
    let col = field.name.clone();
    let ty = match &field.ty {
        odsl_core::FieldType::Scalar(s) => sql_type_for(*s).to_string(),
        odsl_core::FieldType::Ref(r) => format!("UUID REFERENCES \"{}\"(\"id\")", r.model),
        odsl_core::FieldType::InferredRef(s) => s.clone(),
    };
    let mut def = format!("\"{col}\" {ty}");
    if field.has(odsl_core::Intent::Pk) {
        def.push_str(" PRIMARY KEY");
    }
    if !field.has(odsl_core::Intent::Null) && !field.has(odsl_core::Intent::Pk) {
        def.push_str(" NOT NULL");
    }
    if field.has(odsl_core::Intent::Uniq) && !field.has(odsl_core::Intent::Pk) {
        def.push_str(" UNIQUE");
    }
    if let Some(expr) = &field.check_expr {
        def.push_str(&format!(" CHECK ({expr})"));
    }
    def
}

fn sql_type_for(s: odsl_core::ScalarType) -> &'static str {
    match s {
        odsl_core::ScalarType::String => "TEXT",
        odsl_core::ScalarType::Int => "INTEGER",
        odsl_core::ScalarType::BigInt => "BIGINT",
        odsl_core::ScalarType::Float => "DOUBLE",
        odsl_core::ScalarType::Bool => "BOOLEAN",
        odsl_core::ScalarType::DateTime => "TIMESTAMPTZ",
        odsl_core::ScalarType::Date => "DATE",
        odsl_core::ScalarType::Uuid => "UUID",
        odsl_core::ScalarType::Json => "JSONB",
        odsl_core::ScalarType::Binary => "BYTEA",
        odsl_core::ScalarType::Decimal => "NUMERIC",
    }
}

impl LanguageServer for Backend {
    // The omni-trait mandates these associated types. When the backend is driven
    // through `Router::from_language_server`, `NotifyResult` must be
    // `ControlFlow<async_lsp::Result<()>>` and `Error` must convert from
    // `ResponseError`.
    type Error = ResponseError;
    type NotifyResult = ControlFlow<async_lsp::Result<()>>;

    fn initialize(
        &mut self,
        params: InitializeParams,
    ) -> BoxFuture<'static, std::result::Result<InitializeResult, Self::Error>> {
        // Resolve the workspace lint configuration up front so every
        // subsequent publishDiagnostics honours `.odsl-lint.toml` like the CLI.
        self.lint_config = Self::lint_config_from_root(&params);
        Box::pin(async move {
            Ok(InitializeResult {
                capabilities: ServerCapabilities {
                    text_document_sync: Some(TextDocumentSyncCapability::Kind(
                        TextDocumentSyncKind::FULL,
                    )),
                    hover_provider: Some(HoverProviderCapability::Simple(true)),
                    definition_provider: Some(lsp_types::OneOf::Left(true)),
                    document_formatting_provider: Some(lsp_types::OneOf::Left(true)),
                    ..ServerCapabilities::default()
                },
                server_info: Some(lsp_types::ServerInfo {
                    name: "odsl-lsp".into(),
                    version: Some(env!("CARGO_PKG_VERSION").into()),
                }),
            })
        })
    }

    fn did_open(&mut self, params: DidOpenTextDocumentParams) -> Self::NotifyResult {
        let uri = params.text_document.uri;
        let text = params.text_document.text;
        self.docs.insert(uri.to_string(), text.clone());
        self.publish(uri, &text);
        ControlFlow::Continue(())
    }

    fn did_change(&mut self, params: DidChangeTextDocumentParams) -> Self::NotifyResult {
        // FULL sync: the final content change carries the whole document.
        if let Some(change) = params.content_changes.into_iter().last() {
            let uri = params.text_document.uri;
            self.docs.insert(uri.to_string(), change.text.clone());
            self.publish(uri, &change.text);
        }
        ControlFlow::Continue(())
    }

    /// LSP spec: after `shutdown`, the `exit` notification terminates the
    /// server process. Breaking out of the notification handler makes the
    /// async-lsp main loop unwind (instead of blocking on stdin EOF like the
    /// default continue-everything handler does).
    fn exit(&mut self, (): ()) -> Self::NotifyResult {
        ControlFlow::Break(Ok(()))
    }

    fn hover(
        &mut self,
        params: HoverParams,
    ) -> BoxFuture<'static, std::result::Result<Option<Hover>, Self::Error>> {
        // Clone the document text (owned) so the future is 'static and does not
        // borrow `&self`.
        let uri = params.text_document_position_params.text_document.uri;
        let pos = params.text_document_position_params.position;
        let text = self.docs.get(&uri.to_string()).cloned();
        Box::pin(async move {
            let Some(text) = text else {
                return Ok(None);
            };
            let Some(ast) = parse(&text).ok() else {
                return Ok(None);
            };
            let line = (pos.line + 1) as usize; // LSP lines are 0-based.
            let Some(field) = field_at_line(&ast, line) else {
                return Ok(None);
            };
            let contents = HoverContents::Markup(MarkupContent {
                kind: MarkupKind::Markdown,
                value: Self::hover_for_field(&field),
            });
            Ok(Some(Hover {
                contents,
                range: None,
            }))
        })
    }

    fn definition(
        &mut self,
        params: GotoDefinitionParams,
    ) -> BoxFuture<'static, std::result::Result<Option<GotoDefinitionResponse>, Self::Error>> {
        let uri = params
            .text_document_position_params
            .text_document
            .uri
            .clone();
        let pos = params.text_document_position_params.position;
        let text = self.docs.get(&uri.to_string()).cloned();
        Box::pin(async move {
            let Some(text) = text else {
                return Ok(None);
            };
            let ast = match parse(&text) {
                Ok(a) => a,
                Err(_) => return Ok(None),
            };
            let line = (pos.line + 1) as usize;
            let Some(field) = field_at_line(&ast, line) else {
                return Ok(None);
            };
            // Every model the field points at (plain refs, `-relation`, `-m2m`
            // and `-through`); each resolves to its declaration line.
            let locations: Vec<Location> = Self::definition_targets(&field)
                .into_iter()
                .filter_map(|target_model| {
                    ast.models()
                        .find(|(_, m)| m.name == target_model)
                        .map(|(_, m)| m.line)
                })
                .map(|target_line| {
                    let target_line_0 = (target_line.saturating_sub(1)) as u32;
                    Location {
                        uri: uri.clone(),
                        range: lsp_types::Range {
                            start: lsp_types::Position {
                                line: target_line_0,
                                character: 0,
                            },
                            end: lsp_types::Position {
                                line: target_line_0,
                                character: 0,
                            },
                        },
                    }
                })
                .collect();
            match locations.as_slice() {
                [] => Ok(None),
                // One target keeps the compact scalar response the extension
                // already consumed; several targets (relation + through) come
                // back as a full location list.
                [loc] => Ok(Some(GotoDefinitionResponse::Scalar(loc.clone()))),
                _ => Ok(Some(GotoDefinitionResponse::Array(locations.clone()))),
            }
        })
    }

    fn formatting(
        &mut self,
        params: DocumentFormattingParams,
    ) -> BoxFuture<'static, std::result::Result<Option<Vec<TextEdit>>, Self::Error>> {
        let uri = params.text_document.uri;
        let text = self.docs.get(&uri.to_string()).cloned();
        Box::pin(async move {
            let Some(text) = text else {
                return Ok(None);
            };
            Self::format_text(&text).map(Some)
        })
    }
}

/// Map a lint [`Severity`] to the matching LSP diagnostic severity.
/// `Off` never produces a finding, so it cannot reach this mapping.
fn lsp_severity(severity: LintSeverity) -> lsp_types::DiagnosticSeverity {
    match severity {
        LintSeverity::Error => lsp_types::DiagnosticSeverity::ERROR,
        LintSeverity::Warn => lsp_types::DiagnosticSeverity::WARNING,
        LintSeverity::Info => lsp_types::DiagnosticSeverity::INFORMATION,
        LintSeverity::Off => lsp_types::DiagnosticSeverity::HINT,
    }
}

/// A range spanning the whole 1-indexed `line` of `text` (LSP lines are
/// 0-based), so the editor squiggles the offending declaration. Falls back to
/// the default (empty) range when the line is out of bounds.
fn line_range(text: &str, line: usize) -> lsp_types::Range {
    let line0 = line.saturating_sub(1) as u32;
    let len = text
        .lines()
        .nth(line.saturating_sub(1))
        .map_or(0, |l| l.chars().count()) as u32;
    lsp_types::Range {
        start: lsp_types::Position {
            line: line0,
            character: 0,
        },
        end: lsp_types::Position {
            line: line0,
            character: len,
        },
    }
}

/// Find the field declared on `line` (1-based), if any.
fn field_at_line(ast: &odsl_core::Ast, line: usize) -> Option<odsl_core::Field> {
    for (_, model) in ast.models() {
        for (_, f) in model.fields() {
            if f.line == line {
                return Some(f.clone());
            }
        }
    }
    None
}

/// Entry point: read JSON-RPC over stdio and drive the server on the async-io
/// executor. Logging goes to stderr so it never corrupts the stdio JSON-RPC
/// channel on stdout.
pub fn run_stdio() -> std::io::Result<()> {
    let _ = tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(
            tracing_subscriber::EnvFilter::from_default_env()
                .add_directive(tracing::Level::INFO.into()),
        )
        .try_init();

    let stdin = async_io::Async::new(async_lsp::stdio::PipeStdin::lock()?)
        .map_err(|e| std::io::Error::other(e.to_string()))?;
    let stdout = async_io::Async::new(async_lsp::stdio::PipeStdout::lock()?)
        .map_err(|e| std::io::Error::other(e.to_string()))?;

    let (main_loop, _client) =
        MainLoop::new_server(|client| Router::from_language_server(Backend::new(client)));
    async_io::block_on(main_loop.run_buffered(stdin, stdout))
        .map_err(|e: async_lsp::Error| std::io::Error::other(e.to_string()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostics_flag_parse_errors() {
        let diags = Backend::default().diagnostics_for("this is not valid odsl @@@");
        assert!(
            !diags.is_empty(),
            "expected a diagnostic for unparseable input"
        );
        assert_eq!(
            diags[0].severity,
            Some(lsp_types::DiagnosticSeverity::ERROR)
        );
    }

    #[test]
    fn diagnostics_flag_unresolved_reference() {
        // `author User.id` references a model `User` that does not exist.
        let src = "Post\n  id uuid -pk\n  author User.id\n";
        let diags = Backend::default().diagnostics_for(src);
        assert!(
            !diags.is_empty(),
            "expected a validation diagnostic for unresolved reference"
        );
        assert!(
            diags.iter().any(|d| d.message.contains("reference")
                || d.message.to_lowercase().contains("unresolved"))
        );
    }

    #[test]
    fn diagnostics_clean_for_valid_schema() {
        // Satisfies every default lint rule (doc comment, PascalCase name,
        // snake_case fields, audit timestamps) so compile AND lint are clean.
        let src = "/// A registered account holder.\nUser\n  id uuid -pk\n  email string -uniq\n  created_at datetime -tz\n  updated_at datetime -tz\n";
        let diags = Backend::default().diagnostics_for(src);
        assert!(
            diags.is_empty(),
            "lint-clean schema should produce no diagnostics: {diags:?}"
        );
    }

    /// Stable diagnostic `code` of a lint diagnostic, for assertions.
    fn code_str(d: &Diagnostic) -> Option<&str> {
        match &d.code {
            Some(lsp_types::NumberOrString::String(s)) => Some(s.as_str()),
            _ => None,
        }
    }

    /// `editors/vscode-odsl/README.md`, "Language-Server features" bullet 1:
    /// "Diagnostics — parse, validation and lint errors". A schema that parses
    /// and validates cleanly but violates a lint rule must surface the rule as
    /// a lint diagnostic: source `odsl-lint`, the stable rule id as `code`,
    /// the LSP severity matching the lint severity, and a range on the
    /// offending declaration's line.
    #[test]
    fn diagnostics_report_lint_findings() {
        // Parses and validates (`-pk` present), but `user` is not PascalCase:
        // the default lint config flags `model-naming` as a warning.
        let src = "user\n  id uuid -pk\n  email string -uniq\n";
        let diags = Backend::default().diagnostics_for(src);
        let lint = diags
            .iter()
            .find(|d| d.source.as_deref() == Some("odsl-lint"))
            .expect("a lint diagnostic for the non-PascalCase model");
        assert_eq!(
            lint.code,
            Some(lsp_types::NumberOrString::String("model-naming".into()))
        );
        assert_eq!(
            lint.severity,
            Some(lsp_types::DiagnosticSeverity::WARNING),
            "model-naming defaults to warn severity"
        );
        assert_eq!(lint.range.start.line, 0, "range sits on the model line");
        assert!(
            lint.message.to_lowercase().contains("pascalcase"),
            "message should explain the rule, got: {}",
            lint.message
        );
        // Compiler diagnostics (parse/validate) and lint diagnostics coexist:
        // no compile error for this schema.
        assert!(
            !diags.iter().any(|d| d.source.as_deref() == Some("odsl")),
            "schema compiles, so no parse/validate diagnostic: {diags:?}"
        );
    }

    /// A rule disabled via `.odsl-lint.toml` must not produce a diagnostic —
    /// the server honours the same config file `odsl lint` resolves.
    #[test]
    fn diagnostics_honour_lint_config() {
        let src = "user\n  id uuid -pk\n";
        let on = Backend::diagnostics_for_with_config(src, &LintConfig::default());
        assert!(
            on.iter().any(|d| code_str(d) == Some("model-naming")),
            "default config must flag the non-PascalCase model: {on:?}"
        );
        let off = LintConfig::default().with_severity(
            odsl_core::lint::LintRule::ModelNaming,
            odsl_core::lint::Severity::Off,
        );
        let diags = Backend::diagnostics_for_with_config(src, &off);
        assert!(
            !diags.iter().any(|d| code_str(d) == Some("model-naming")),
            "`model-naming = \"off\"` must silence the rule: {diags:?}"
        );
    }

    /// `editors/vscode-odsl/README.md`, bullet 3: go-to-definition must also
    /// jump from `-relation`, `-m2m` and `-through` fields to the target
    /// model's declaration — not only from `Ref` typed fields like
    /// `author User.id`.
    #[test]
    fn definition_targets_cover_relation_m2m_through() {
        let src = "User\n  id uuid -pk\nPost\n  id uuid -pk\n  author User.id\nTag\n  id uuid -pk\nPostTag\n  id uuid -pk\nWorkspace\n  id uuid -pk\n  posts -relation Post\n  labels -m2m Tag\n  docs -relation Post -through PostAuthor\n";
        let ast = parse(src).unwrap();
        let target_of = |name: &str| -> Vec<String> {
            let field = ast
                .models()
                .flat_map(|(_, m)| m.fields())
                .find(|(_, f)| f.name == name)
                .map(|(_, f)| f.clone())
                .unwrap();
            Backend::definition_targets(&field)
        };
        assert_eq!(target_of("author"), vec!["User"], "Ref field unchanged");
        assert_eq!(target_of("posts"), vec!["Post"], "-relation target");
        assert_eq!(target_of("labels"), vec!["Tag"], "-m2m target");
        assert_eq!(
            target_of("docs"),
            vec!["Post", "PostAuthor"],
            "-relation plus -through jump to both declarations"
        );
    }

    /// End-to-end handshake: drive the server in-process through an in-memory
    /// async transport (no OS pipes required) and assert that an `initialize`
    /// followed by a `didOpen` of an invalid schema yields a
    /// `publishDiagnostics` notification carrying the validation error.
    #[test]
    fn server_publishes_diagnostics_over_handshake() {
        async_io::block_on(async {
            // Build well-formed LSP frames programmatically so Content-Length is
            // always exact.
            fn frame(json: &str) -> String {
                format!("Content-Length: {}\r\n\r\n{}", json.len(), json)
            }
            let init = frame(
                r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"capabilities":{}}}"#,
            );
            let uri = "file:///x.odsl";
            let text = "Post\n  id uuid -pk\n  author User.id\n";
            let did_open_json = serde_json::to_string(&serde_json::json!({
                "jsonrpc": "2.0",
                "method": "textDocument/didOpen",
                "params": {
                    "textDocument": {
                        "uri": uri,
                        "languageId": "odsl",
                        "version": 1,
                        "text": text,
                    }
                }
            }))
            .unwrap();
            let did_open = frame(&did_open_json);
            let exit = frame(r#"{"jsonrpc":"2.0","method":"exit","params":null}"#);
            let input = format!("{init}{did_open}{exit}");

            let out = std::sync::Arc::new(std::sync::Mutex::new(Vec::<u8>::new()));

            let (main_loop, _client) =
                MainLoop::new_server(|client| Router::from_language_server(Backend::new(client)));

            let out_writer = OutWriter(out.clone());
            // The loop returns `Err(Eof)` once stdin closes (our Cursor is
            // exhausted after the `exit` frame); that is a clean shutdown, not a
            // failure. We only care that the diagnostic was published first.
            let _ = main_loop
                .run(futures::io::Cursor::new(input.into_bytes()), out_writer)
                .await;

            let captured = out.lock().unwrap().clone();
            let text = String::from_utf8_lossy(&captured);
            assert!(
                text.contains("publishDiagnostics"),
                "expected a publishDiagnostics frame, got:\n{text}"
            );
            assert!(
                text.contains("UnresolvedReference") || text.contains("reference"),
                "diagnostic should name the unresolved reference, got:\n{text}"
            );
        });
    }

    #[test]
    fn hover_builds_rust_and_sql_for_field() {
        let src = "User\n  id uuid -pk\n  email string -uniq\n  age int -check \"age >= 18\"\n  bio string -null\n";
        let ast = parse(src).unwrap();
        // Find the `age` field (line 4 in 1-based; fields start at line 3).
        let age = ast
            .models()
            .flat_map(|(_, m)| m.fields())
            .find(|(_, f)| f.name == "age")
            .map(|(_, f)| f.clone())
            .unwrap();
        let hover = Backend::hover_for_field(&age);
        assert!(
            hover.contains("`i32`"),
            "hover should show Rust type: {hover}"
        );
        assert!(
            hover.contains("CHECK (age >= 18)"),
            "hover should show SQL check: {hover}"
        );

        let bio = ast
            .models()
            .flat_map(|(_, m)| m.fields())
            .find(|(_, f)| f.name == "bio")
            .map(|(_, f)| f.clone())
            .unwrap();
        let bio_hover = Backend::hover_for_field(&bio);
        assert!(
            bio_hover.contains("Option<String>"),
            "nullable -> Option: {bio_hover}"
        );
    }

    #[test]
    fn definition_resolves_reference_to_model_line() {
        let src = "User\n  id uuid -pk\nPost\n  id uuid -pk\n  author User.id\n";
        let ast = parse(src).unwrap();
        let line = ast
            .models()
            .flat_map(|(_, m)| m.fields())
            .find(|(_, f)| f.name == "author")
            .map(|(_, f)| f.line)
            .unwrap();
        let field = field_at_line(&ast, line).unwrap();
        let target = Backend::definition_targets(&field);
        assert_eq!(target, vec!["User".to_string()]);
    }

    /// `textDocument/formatting` must run the exact same pipeline as
    /// `odsl fmt` (parse → validate → `format_ast`), so the editor and the CLI
    /// always agree on canonical layout: models sorted by name, two-space field
    /// indent, no stray blank lines or trailing whitespace.
    #[test]
    fn format_text_normalizes_layout() {
        // Messy-but-parseable input: stray blank lines between fields and models
        // out of canonical order (the grammar itself rejects trailing
        // whitespace and collapsed token spacing, which `odsl fmt` then
        // re-emits canonically).
        let src = "User\n\n  id uuid -pk\n\n\n  email string -uniq\nPost\n  id uuid -pk\n";
        let edits = Backend::format_text(src).expect("valid schema must format");
        assert_eq!(edits.len(), 1, "full-document replace is a single edit");
        // The formatter sorts models by name: `Post` before `User`.
        let expected = "Post\n  id uuid -pk\n\nUser\n  id uuid -pk\n  email string -uniq\n";
        assert_eq!(edits[0].new_text, expected);
    }

    /// A schema with a compile error (unresolved reference) cannot be formatted
    /// — the server must answer with a request error instead of emitting code
    /// from an invalid AST.
    #[test]
    fn format_text_rejects_invalid_schema() {
        let src = "Post\n  id uuid -pk\n  author User.id\n";
        assert!(Backend::format_text(src).is_err());
    }

    /// End-to-end: a real `textDocument/formatting` request over the in-memory
    /// transport must come back with a full-document `TextEdit` carrying the
    /// canonical text, and `initialize` must advertise the formatting
    /// capability the extension's client needs.
    #[test]
    fn server_answers_formatting_request_over_handshake() {
        async_io::block_on(async {
            fn frame(json: &str) -> String {
                format!("Content-Length: {}\r\n\r\n{}", json.len(), json)
            }
            let init = frame(
                r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"capabilities":{}}}"#,
            );
            let uri = "file:///x.odsl";
            let text = "User\n  id uuid -pk\n\n\n  email string -uniq\nPost\n  id uuid -pk\n";
            let did_open = frame(
                &serde_json::to_string(&serde_json::json!({
                    "jsonrpc": "2.0",
                    "method": "textDocument/didOpen",
                    "params": {
                        "textDocument": {
                            "uri": uri,
                            "languageId": "odsl",
                            "version": 1,
                            "text": text,
                        }
                    }
                }))
                .unwrap(),
            );
            let formatting = frame(
                &serde_json::to_string(&serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": 2,
                    "method": "textDocument/formatting",
                    "params": {
                        "textDocument": { "uri": uri },
                        "options": { "tabSize": 2, "insertSpaces": true }
                    }
                }))
                .unwrap(),
            );
            let exit = frame(r#"{"jsonrpc":"2.0","method":"exit","params":null}"#);
            let input = format!("{init}{did_open}{formatting}{exit}");

            let out = std::sync::Arc::new(std::sync::Mutex::new(Vec::<u8>::new()));
            let (main_loop, _client) =
                MainLoop::new_server(|client| Router::from_language_server(Backend::new(client)));

            let _ = main_loop
                .run(
                    futures::io::Cursor::new(input.into_bytes()),
                    OutWriter(out.clone()),
                )
                .await;

            let captured_bytes = out.lock().unwrap().clone();
            let captured = String::from_utf8_lossy(&captured_bytes);
            // `initialize` advertises the capability the client checks.
            assert!(
                captured.contains("documentFormattingProvider"),
                "initialize must advertise formatting support, got:\n{captured}"
            );
            // The response for request id 2 carries the full-document edit.
            let response = captured
                .split("Content-Length:")
                .find_map(|chunk| {
                    let body = chunk.split_once("\r\n\r\n")?.1;
                    let v: serde_json::Value = serde_json::from_str(body.trim()).ok()?;
                    (v.get("id")? == &serde_json::json!(2)).then_some(v)
                })
                .expect("a JSON-RPC response frame for id 2");
            let edit = &response["result"][0];
            assert_eq!(
                edit["newText"].as_str().unwrap(),
                "Post\n  id uuid -pk\n\nUser\n  id uuid -pk\n  email string -uniq\n"
            );
            // Full-document replace: the edit starts at the very beginning.
            assert_eq!(edit["range"]["start"]["line"].as_u64().unwrap(), 0);
        });
    }

    /// End-to-end: `textDocument/definition` over the in-memory transport from
    /// a `-relation` field must jump to the target model's declaration line.
    /// README bullet 3 promises this for `-relation`/`-m2m`/`-through`.
    #[test]
    fn server_answers_definition_request_over_handshake() {
        async_io::block_on(async {
            fn frame(json: &str) -> String {
                format!("Content-Length: {}\r\n\r\n{}", json.len(), json)
            }
            let init = frame(
                r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"capabilities":{}}}"#,
            );
            // `comments -relation Comment` sits on source line 5 (0-based 4);
            // the `Comment` model is declared on 0-based line 5.
            let uri = "file:///x.odsl";
            let text = "User\n  id uuid -pk\nPost\n  id uuid -pk\n  comments -relation Comment\nComment\n  id uuid -pk\n";
            let did_open = frame(
                &serde_json::to_string(&serde_json::json!({
                    "jsonrpc": "2.0",
                    "method": "textDocument/didOpen",
                    "params": {
                        "textDocument": {
                            "uri": uri,
                            "languageId": "odsl",
                            "version": 1,
                            "text": text,
                        }
                    }
                }))
                .unwrap(),
            );
            let definition = frame(
                &serde_json::to_string(&serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": 2,
                    "method": "textDocument/definition",
                    "params": {
                        "textDocument": { "uri": uri },
                        "position": { "line": 4, "character": 12 }
                    }
                }))
                .unwrap(),
            );
            let exit = frame(r#"{"jsonrpc":"2.0","method":"exit","params":null}"#);
            let input = format!("{init}{did_open}{definition}{exit}");

            let out = std::sync::Arc::new(std::sync::Mutex::new(Vec::<u8>::new()));
            let (main_loop, _client) =
                MainLoop::new_server(|client| Router::from_language_server(Backend::new(client)));

            let _ = main_loop
                .run(
                    futures::io::Cursor::new(input.into_bytes()),
                    OutWriter(out.clone()),
                )
                .await;

            let captured_bytes = out.lock().unwrap().clone();
            let captured = String::from_utf8_lossy(&captured_bytes);
            let response = captured
                .split("Content-Length:")
                .find_map(|chunk| {
                    let body = chunk.split_once("\r\n\r\n")?.1;
                    let v: serde_json::Value = serde_json::from_str(body.trim()).ok()?;
                    (v.get("id")? == &serde_json::json!(2)).then_some(v)
                })
                .expect("a JSON-RPC response frame for id 2");
            let loc = &response["result"];
            assert_eq!(
                loc["uri"].as_str(),
                Some(uri),
                "definition resolves inside the same document"
            );
            assert_eq!(
                loc["range"]["start"]["line"].as_u64().unwrap(),
                5,
                "must land on the `Comment` model declaration (0-based line 5), got: {response}"
            );
        });
    }

    /// End-to-end: a lint violation must surface in the real
    /// `publishDiagnostics` notification over the in-memory transport, with
    /// the stable rule id as the diagnostic `code`.
    #[test]
    fn server_publishes_lint_diagnostics_over_handshake() {
        async_io::block_on(async {
            fn frame(json: &str) -> String {
                format!("Content-Length: {}\r\n\r\n{}", json.len(), json)
            }
            let init = frame(
                r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"capabilities":{}}}"#,
            );
            let uri = "file:///x.odsl";
            let text = "user\n  id uuid -pk\n  email string -uniq\n";
            let did_open = frame(
                &serde_json::to_string(&serde_json::json!({
                    "jsonrpc": "2.0",
                    "method": "textDocument/didOpen",
                    "params": {
                        "textDocument": {
                            "uri": uri,
                            "languageId": "odsl",
                            "version": 1,
                            "text": text,
                        }
                    }
                }))
                .unwrap(),
            );
            let exit = frame(r#"{"jsonrpc":"2.0","method":"exit","params":null}"#);
            let input = format!("{init}{did_open}{exit}");

            let out = std::sync::Arc::new(std::sync::Mutex::new(Vec::<u8>::new()));
            let (main_loop, _client) =
                MainLoop::new_server(|client| Router::from_language_server(Backend::new(client)));

            let _ = main_loop
                .run(
                    futures::io::Cursor::new(input.into_bytes()),
                    OutWriter(out.clone()),
                )
                .await;

            let captured_bytes = out.lock().unwrap().clone();
            let captured = String::from_utf8_lossy(&captured_bytes);
            assert!(
                captured.contains("publishDiagnostics"),
                "expected a publishDiagnostics frame, got:\n{captured}"
            );
            assert!(
                captured.contains("model-naming"),
                "lint diagnostic must carry the stable rule id, got:\n{captured}"
            );
        });
    }

    /// `AsyncWrite` sink that appends every written frame to a shared buffer.
    struct OutWriter(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

    impl futures::io::AsyncWrite for OutWriter {
        fn poll_write(
            self: std::pin::Pin<&mut Self>,
            _cx: &mut std::task::Context<'_>,
            buf: &[u8],
        ) -> std::task::Poll<std::io::Result<usize>> {
            self.0.lock().unwrap().extend_from_slice(buf);
            std::task::Poll::Ready(Ok(buf.len()))
        }

        fn poll_flush(
            self: std::pin::Pin<&mut Self>,
            _cx: &mut std::task::Context<'_>,
        ) -> std::task::Poll<std::io::Result<()>> {
            std::task::Poll::Ready(Ok(()))
        }

        fn poll_close(
            self: std::pin::Pin<&mut Self>,
            _cx: &mut std::task::Context<'_>,
        ) -> std::task::Poll<std::io::Result<()>> {
            std::task::Poll::Ready(Ok(()))
        }
    }
}
