import * as vscode from 'vscode';
import {
  LanguageClient,
  LanguageClientOptions,
  ServerOptions,
  TransportKind,
} from 'vscode-languageclient/node';
import { resolveServerCommand } from './serverResolve';

let client: LanguageClient | undefined;

/**
 * Start the ODSL language server (`odsl lsp`) and connect it to every
 * `.odsl` document.
 *
 * The server is spawned as a real child process over stdio and reuses the
 * exact compiler pipeline as `odsl build` / `odsl migrate`, so the editor
 * gets diagnostics, hover (Rust type + SQL column definition),
 * go-to-definition for `-relation`/`-m2m` references and
 * `textDocument/formatting` (the canonical layout produced by `odsl fmt`)
 * without any second parser implementation in JavaScript.
 *
 * When the server cannot be started (the `odsl` CLI is not installed / not on
 * PATH), the extension degrades to highlighting only and surfaces the reason,
 * instead of failing silently.
 */
export async function activate(context: vscode.ExtensionContext): Promise<void> {
  const config = vscode.workspace.getConfiguration('odsl');
  const configuredPath = config.get<string>('server.path', '');
  const workspaceRoot = vscode.workspace.workspaceFolders?.[0]?.uri.fsPath;
  const server = resolveServerCommand(configuredPath, workspaceRoot);

  const serverOptions: ServerOptions = {
    command: server.command,
    args: server.args,
    transport: TransportKind.stdio,
  };

  const clientOptions: LanguageClientOptions = {
    documentSelector: [{ language: 'odsl', scheme: 'file' }],
  };

  client = new LanguageClient('odsl', 'ODSL', serverOptions, clientOptions);

  try {
    await client.start();
  } catch {
    // The client logs the underlying spawn error to its output channel; here
    // we make sure the user sees *why* there are no diagnostics.
    client = undefined;
    void vscode.window.showWarningMessage(
      `ODSL: could not start the language server (\`${server.command}\`). ` +
        'Install the `odsl` CLI (cargo install odsl-cli) and make sure it is on ' +
        'PATH, or point `odsl.server.path` at it. Syntax highlighting is still active.',
    );
  }
}

export function deactivate(): Thenable<void> | undefined {
  return client?.stop();
}
