import * as path from 'node:path';

/**
 * The command the extension spawns to bootstrap the ODSL language server.
 *
 * `command` is exactly what `ChildProcess.spawn` receives; `args` is the
 * fixed subcommand set (`odsl lsp` runs the stdio LSP server).
 */
export interface ServerCommand {
  command: string;
  args: string[];
}

/**
 * Resolve how to start `odsl lsp` from the `odsl.server.path` setting.
 *
 * - empty/whitespace setting: spawn `odsl` from PATH (the standard install —
 *   `cargo install odsl-cli` or a release binary on PATH);
 * - absolute path: used verbatim;
 * - relative path: resolved against the workspace root, so a project can pin
 *   its own server build (e.g. `bin/odsl` committed per-project).
 *
 * This module must stay free of `vscode` imports so it can be unit-tested
 * with plain Node (`npm test` runs the compiled JS).
 */
export function resolveServerCommand(
  configuredPath: string | undefined,
  workspaceRoot: string | undefined,
): ServerCommand {
  const trimmed = (configuredPath ?? '').trim();
  if (trimmed.length === 0) {
    return { command: 'odsl', args: ['lsp'] };
  }
  if (path.isAbsolute(trimmed)) {
    return { command: trimmed, args: ['lsp'] };
  }
  const command = workspaceRoot ? path.join(workspaceRoot, trimmed) : trimmed;
  return { command, args: ['lsp'] };
}
