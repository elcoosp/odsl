// Tests for the compiled `out/serverResolve.js` module — the pure (no `vscode`
// import) half of the extension that decides how the ODSL language server is
// bootstrapped. Run with `npm test` (Node's built-in test runner) after
// `npm run compile`.
//
// This is the real seam of the extension milestone: the resolved
// `{ command, args }` is exactly what `ChildProcess.spawn` receives when the
// extension starts `odsl lsp`.
import test from 'node:test';
import assert from 'node:assert/strict';
import { resolveServerCommand } from '../out/serverResolve.js';

test('default: spawns `odsl lsp` from PATH when no path is configured', () => {
  const cmd = resolveServerCommand('', '/home/me/myapp');
  assert.deepStrictEqual(cmd, { command: 'odsl', args: ['lsp'] });
});

test('default: still spawns `odsl lsp` when the setting is unset', () => {
  const cmd = resolveServerCommand(undefined, '/home/me/myapp');
  assert.deepStrictEqual(cmd, { command: 'odsl', args: ['lsp'] });
});

test('absolute configured path is used verbatim with `lsp` appended', () => {
  const cmd = resolveServerCommand('/usr/local/bin/odsl', '/home/me/myapp');
  assert.deepStrictEqual(cmd, { command: '/usr/local/bin/odsl', args: ['lsp'] });
});

test('relative configured path resolves against the workspace root', () => {
  const cmd = resolveServerCommand('bin/odsl', '/home/me/myapp');
  assert.strictEqual(cmd.command, '/home/me/myapp/bin/odsl');
  assert.deepStrictEqual(cmd.args, ['lsp']);
});

test('relative path without a workspace root stays relative (spawn fails visibly)', () => {
  const cmd = resolveServerCommand('bin/odsl', undefined);
  assert.deepStrictEqual(cmd, { command: 'bin/odsl', args: ['lsp'] });
});

test('whitespace-only configuration falls back to PATH lookup', () => {
  const cmd = resolveServerCommand('   ', '/home/me/myapp');
  assert.deepStrictEqual(cmd, { command: 'odsl', args: ['lsp'] });
});
