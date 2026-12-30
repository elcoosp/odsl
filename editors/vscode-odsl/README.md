# ODSL for Visual Studio Code

Syntax highlighting and language-server integration for the Open Schema
Definition Language (`.odsl` files): models, fields, intent flags (`-pk`,
`-uniq`, `-tz`, …), `use` imports, `config` blocks, custom types, views,
seeds, doc comments (`///`) and string literals.

## Install

Copy or symlink this folder into your VS Code extensions directory
(`~/.vscode/extensions/`) and reload the window, or package it with
[`vsce`](https://code.visualstudio.com/api/working-with-extensions/publishing-extension):

```sh
cd editors/vscode-odsl
npx @vscode/vsce package
```

## Language-Server features

When the `odsl` CLI is installed (PATH) the extension spawns `odsl lsp` as a
child process over stdio (`vscode-languageclient`) and gives every `.odsl`
editor window:

- **Diagnostics** — parse, validation and lint errors, produced by the exact
  same compiler pipeline as `odsl build` / `odsl migrate`, so editor squiggles
  always match what the compiler will tell you on the CLI.
- **Hover** — the inferred Rust type and the SQL column definition of the
  field under the cursor.
- **Go-to-definition** — jump from an `author User.id` reference (or
  `-relation`/`-m2m`/`-through`) to the target model's declaration.
- **Formatting** — `textDocument/formatting` (Shift+Alt+F / format on save)
  returns the canonical layout of `odsl fmt`: models sorted by name, two-space
  field indent, no stray blank lines.

### Requirements

The `odsl` CLI must be runnable. Resolution order
(`odsl.server.path` setting):

1. empty (default) — `odsl` from `PATH` (`cargo install odsl-cli`);
2. absolute path — used verbatim;
3. relative path — resolved against the workspace root, so a project can pin
   its own server build (e.g. `bin/odsl`).

If the server cannot be started the extension degrades to highlighting only
and shows a warning explaining why. `odsl.trace.server` (off / messages /
verbose) mirrors the communication into the `ODSL` output channel for
debugging.

## Building and testing

```sh
npm ci
npm run compile   # tsc -p . → out/extension.js
npm test          # Node built-in runner: server-path resolution (pure JS)
ODSL_BIN=../../target/debug/odsl npm test   # + real `odsl lsp` stdio smoke
```

The stdio smoke test spawns the real `odsl lsp` binary and exercises
initialize → didOpen → publishDiagnostics → didChange → formatting →
shutdown/exit over the wire — the same session the extension performs.

## Validation

`editors/vscode-odsl` JSON manifests (`package.json`,
`language-configuration.json`, `syntaxes/odsl.tmLanguage.json`) are checked
for well-formedness, and the TypeScript sources are compiled with `tsc
--noEmit`-level strictness, by the CI `extension` job; the job also runs
`npm test`.
