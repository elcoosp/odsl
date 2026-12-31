// End-to-end smoke test over a REAL spawned `odsl lsp` process (stdio
// JSON-RPC) — the exact runtime seam the extension exercises through
// `vscode-languageclient`. Skipped unless `ODSL_BIN` names the built CLI
// binary; CI sets it after `cargo build -p odsl-cli`.
//
//   ODSL_BIN=./target/debug/odsl node --test tests/stdio-smoke.test.mjs
import test from 'node:test';
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';

const bin = process.env.ODSL_BIN;

function frame(json) {
  const body = JSON.stringify(json);
  return Buffer.from(`Content-Length: ${Buffer.byteLength(body)}\r\n\r\n${body}`);
}

test('odsl lsp answers diagnostics (parse + lint), definition and formatting over real stdio', { skip: !bin && 'ODSL_BIN not set (build the odsl CLI first)' }, async () => {
  const child = spawn(bin, ['lsp'], { stdio: ['pipe', 'pipe', 'pipe'] });
  let stderr = '';
  child.stderr.on('data', (d) => (stderr += d));

  const frames = [];
  let buffer = Buffer.alloc(0);
  const waiters = [];
  child.stdout.on('data', (chunk) => {
    buffer = Buffer.concat([buffer, chunk]);
    for (;;) {
      const headerEnd = buffer.indexOf('\r\n\r\n');
      if (headerEnd < 0) return;
      const header = buffer.subarray(0, headerEnd).toString();
      const len = Number(/Content-Length: (\d+)/.exec(header)?.[1]);
      if (!Number.isFinite(len) || buffer.length < headerEnd + 4 + len) return;
      const body = buffer.subarray(headerEnd + 4, headerEnd + 4 + len).toString();
      buffer = buffer.subarray(headerEnd + 4 + len);
      const msg = JSON.parse(body);
      frames.push(msg);
      for (let i = waiters.length - 1; i >= 0; i--) {
        if (waiters[i].pred(msg)) {
          waiters[i].resolve(msg);
          waiters.splice(i, 1);
        }
      }
    }
  });

  const waitFor = (pred, what) =>
    new Promise((resolve, reject) => {
      const already = frames.find(pred);
      if (already) return resolve(already);
      const timer = setTimeout(
        () => reject(new Error(`timed out waiting for ${what}; stderr: ${stderr.slice(-2000)}`)),
        15_000,
      );
      waiters.push({
        pred: (m) => {
          if (pred(m)) {
            clearTimeout(timer);
            return true;
          }
          return false;
        },
        resolve,
      });
    });

  const send = (msg) => child.stdin.write(frame(msg));
  const uri = 'file:///smoke.odsl';

  send({ jsonrpc: '2.0', id: 1, method: 'initialize', params: { capabilities: {} } });
  await waitFor((m) => m.id === 1 && m.result, 'initialize response');
  send({ jsonrpc: '2.0', method: 'initialized', params: {} });

  // An invalid schema must surface as a publishDiagnostics notification.
  send({
    jsonrpc: '2.0',
    method: 'textDocument/didOpen',
    params: {
      textDocument: {
        uri,
        languageId: 'odsl',
        version: 1,
        text: 'Post\n  id uuid -pk\n  author User.id\n',
      },
    },
  });
  const diag = await waitFor(
    (m) => m.method === 'textDocument/publishDiagnostics' && m.params.diagnostics.length > 0,
    'publishDiagnostics for invalid schema',
  );
  assert.ok(
    diag.params.diagnostics.some((d) => /User|reference/i.test(d.message)),
    `diagnostic should name the unresolved reference, got: ${JSON.stringify(diag.params.diagnostics)}`,
  );

  // Replace the buffer with a valid schema that violates a lint rule
  // (`user` is not PascalCase): the README promises lint errors in the
  // editor squiggles, on the same pipeline `odsl lint` uses.
  send({
    jsonrpc: '2.0',
    method: 'textDocument/didChange',
    params: {
      textDocument: { uri, version: 2 },
      contentChanges: [
        {
          text:
            '/// A registered account holder.\n' +
            'user\n' +
            '  id uuid -pk\n' +
            '  created_at datetime -tz\n' +
            '  updated_at datetime -tz\n',
        },
      ],
    },
  });
  const lint = await waitFor(
    (m) =>
      m.method === 'textDocument/publishDiagnostics' &&
      m.params.diagnostics.some((d) => d.code === 'model-naming'),
    'lint publishDiagnostics carrying the model-naming rule id',
  );
  const lintDiag = lint.params.diagnostics.find((d) => d.code === 'model-naming');
  assert.equal(lintDiag.source, 'odsl-lint', 'lint diagnostics carry the odsl-lint source');
  assert.equal(lintDiag.severity, 2, 'model-naming defaults to warning severity');
  assert.equal(lintDiag.range.start.line, 1, 'the squiggle sits on the offending model line');

  // Fixing the name makes the schema lint-clean: diagnostics must be empty.
  send({
    jsonrpc: '2.0',
    method: 'textDocument/didChange',
    params: {
      textDocument: { uri, version: 3 },
      contentChanges: [
        {
          text:
            '/// A registered account holder.\n' +
            'User\n' +
            '  id uuid -pk\n' +
            '  created_at datetime -tz\n' +
            '  updated_at datetime -tz\n',
        },
      ],
    },
  });
  const clean = await waitFor(
    (m) => m.method === 'textDocument/publishDiagnostics' && m.params.diagnostics.length === 0,
    'clean publishDiagnostics after fixing the schema',
  );
  assert.equal(clean.params.uri, uri);

  // Go-to-definition: a `-relation` field in a second document must jump to
  // the target model's declaration (README bullet 3).
  const relUri = 'file:///rel-smoke.odsl';
  send({
    jsonrpc: '2.0',
    method: 'textDocument/didOpen',
    params: {
      textDocument: {
        uri: relUri,
        languageId: 'odsl',
        version: 1,
        text:
          'User\n  id uuid -pk\nPost\n  id uuid -pk\n  comments -relation Comment\nComment\n  id uuid -pk\n',
      },
    },
  });
  send({
    jsonrpc: '2.0',
    id: 2,
    method: 'textDocument/definition',
    params: {
      textDocument: { uri: relUri },
      position: { line: 4, character: 12 },
    },
  });
  const def = await waitFor((m) => m.id === 2, 'definition response');
  assert.equal(
    def.result.range.start.line,
    5,
    'goto-definition from `-relation Comment` lands on the Comment model',
  );

  send({
    jsonrpc: '2.0',
    id: 3,
    method: 'textDocument/formatting',
    params: {
      textDocument: { uri },
      options: { tabSize: 2, insertSpaces: true },
    },
  });
  const fmt = await waitFor((m) => m.id === 3 && m.result, 'formatting response');
  assert.deepEqual(
    fmt.result[0].newText.split('\n'),
    [
      '/// A registered account holder.',
      'User',
      '  id uuid -pk',
      '  created_at datetime -tz',
      '  updated_at datetime -tz',
      '',
    ],
    'formatting must return the canonical odsl fmt layout',
  );

  send({ jsonrpc: '2.0', id: 4, method: 'shutdown', params: null });
  await waitFor((m) => m.id === 4, 'shutdown response');
  send({ jsonrpc: '2.0', method: 'exit', params: null });
  await new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error('server did not exit')), 5_000);
    child.on('exit', (code) => {
      clearTimeout(timer);
      resolve(code);
    });
  });

  child.kill();
});
