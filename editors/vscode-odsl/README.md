# ODSL for Visual Studio Code

Syntax highlighting for the Open Schema Definition Language (`.odsl` files):
models, fields, intent flags (`-pk`, `-uniq`, `-tz`, …), `use` imports,
`config` blocks, custom types, views, seeds, doc comments (`///`) and string
literals.

## Install

Copy or symlink this folder into your VS Code extensions directory
(`~/.vscode/extensions/`) and reload the window, or package it with
[`vsce`](https://code.visualstudio.com/api/working-with-extensions/publishing-extension):

```sh
cd editors/vscode-odsl
npx @vscode/vsce package
```

## Language-Server features

This extension ships the TextMate grammar. Rich diagnostics (parse and
validation errors, lint findings) come from the bundled `odsl lsp` command —
install the `odsl` CLI and run `odsl lsp`; it speaks LSP over stdio so any
LSP client can attach.

## Validation

`editors/vscode-odsl` JSON manifests (`package.json`,
`language-configuration.json`, `syntaxes/odsl.tmLanguage.json`) are checked
for well-formedness by the CI `docs` job.
