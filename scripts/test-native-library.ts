import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { LIBRARY_PACK_SCHEMA } from '../src/math/libraryPacks';
import { canonicalMathJson, mathDigest } from '../src/math/mathRuntimeIo';
import { getLeanTaskEnvironment, type LeanTaskEnvironment } from '../src/math/leanTaskEnvironment';
import { writeLibraryCatalog } from '../src/solver/libraryCatalog';

const root = fileURLToPath(new URL('..', import.meta.url));
const binary = process.env.THEOREMOS_TEST_AGENT_BINARY ?? path.join(root, 'target/release/theorem-os-agent');
const fixture = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'native-library-')));
const receipt = mathDigest('private-fixture-receipt');
const seed = 'a'.repeat(40);
const ledger = path.join(fixture, 'LIBRARY_REQUEST.json');
const original = path.join(root, 'scripts/mathematics/library.ts');
let count = 0;
try {
  const file = 'Submission/Library/Demo/Core.lean';
  const source =
    'namespace Demo\nstructure Box where\n  value : Nat\n\n' +
    'theorem add_zero_ok (n : Nat) : n + 0 = n := by rfl\n' +
    'theorem is_cube (n : Nat) (h : n = 3) : n = 3 := h\n' +
    'theorem is_square (n m : Nat) : n * m = m * n := Nat.mul_comm _ _\n' +
    'theorem is_iff (p : Prop) : p ↔ p := Iff.rfl\n' +
    '-- 中文😀\\\t\n'.repeat(150) +
    'end Demo\n';
  const built = writeLibraryCatalog(path.join(fixture, 'release'), {
    id: 'fixture/module',
    revision: 'v1',
    environment: 'standard',
    packs: [
      {
        schema: LIBRARY_PACK_SCHEMA,
        modules: [
          { file, source, origin: { kind: 'upstream', repository: 'offline', commit: seed, file: 'Demo.lean' } },
        ],
      },
    ],
  });
  const setContext = (catalog: string, digest: string, options: Record<string, unknown> = {}) =>
    fs.writeFileSync(
      path.join(fixture, 'LIBRARY.json'),
      canonicalMathJson({
        schema: 'theorem-os.library-access.v1',
        catalog: { file: catalog, digest },
        seedCommit: seed,
        problemReceiptDigest: receipt,
        frozenFiles: {},
        ...options,
      }),
    );
  setContext(built.file, built.digest);
  const compare = (args: string[], expectedError?: string) => {
    const launch = (legacy: boolean) => {
      fs.rmSync(ledger, { force: true });
      const r = spawnSync(
        legacy ? process.execPath : binary,
        [...(legacy ? [original] : ['library']), ...args, '--worktree', fixture],
        { encoding: 'utf8', cwd: fixture, timeout: 30000 },
      );
      assert.ifError(r.error);
      return {
        status: r.status,
        stderr: r.stderr.trim(),
        packet: r.stdout ? JSON.parse(r.stdout) : undefined,
        bytes: fs.existsSync(ledger) ? fs.readFileSync(ledger) : undefined,
      };
    };
    const old = launch(true),
      native = launch(false);
    assert.equal(old.status, expectedError ? 1 : 0, old.stderr);
    if (expectedError) assert.match(old.stderr, new RegExp(expectedError));
    assert.deepEqual(native, old, args.join(' '));
    count++;
    return native.packet;
  };
  for (const [q, g] of [
    ['Demo.is_square', ''],
    ['#check @_root_.Demo.is_square', ''],
    ['square', ''],
    ['Demo.Box and Demo.is_cube', ''],
    ['unrelated', ''],
    ['square cube from saved proof', ''],
    ['', '∀ (x : Nat), x + 0 = x'],
    ['', '∀ (a b : Nat), a * b = b * a'],
    ['', 'case first\nx : Nat\n⊢ x + 0 = x'],
    ['', 'p → p'],
    ['Demo', 'forall (x : Nat), x = x'],
  ])
    compare(['search', '--query', q!, '--goal', g!]);
  for (const bad of ['0', '33', '2.5']) compare(['search', '--query', 'x', '--limit', bad], 'library_search_limit');
  compare(['search', '--query', 'a'.repeat(4001)], 'math_knowledge_invalid_query');
  let offset = 0,
    joined = '';
  do {
    const p = compare(['get', '--name', '_root_.Demo.Box', '--offset', String(offset), '--max-bytes', '1280']);
    joined += p.source.text;
    offset = p.source.nextOffset;
  } while (offset !== null);
  assert.equal(joined, source);
  compare(['get', '--name', 'Demo.add_zero_ok', '--offset', String(source.indexOf('😀') + 1)], 'library_source_offset');
  compare(['get', '--name', 'Demo.missing'], 'math_library_catalog_declaration_missing');
  compare([
    'request',
    '--name',
    '_root_.Demo.Box',
    '--name',
    'Demo.Box',
    '--name',
    'Demo.is_square',
    '--reason',
    '  Use the module.  ',
  ]);
  assert.equal(fs.statSync(ledger).mode & 0o777, 0o600);
  compare(['request', '--name', '  ', '--reason', 'Use it.'], 'too_small');
  compare(['request', '--name', 'x'.repeat(513), '--reason', 'Use it.'], 'too_big');
  compare(['request', '--name', 'Demo.Box', '--reason', ' '], 'too_small');
  setContext(built.file, built.digest, { frozenFiles: { [file]: mathDigest(source) } });
  compare(['request', '--name', 'Demo.is_cube', '--reason', 'existing']);
  assert(!fs.existsSync(ledger));
  setContext(built.file, built.digest, { requestInstallation: false });
  compare(['request', '--name', 'Demo.is_cube', '--reason', 'member'], 'math_library_request_lead_required');
  setContext(built.file, receipt);
  compare(['get', '--name', 'Demo.Box'], 'math_library_catalog_changed');
  const catalogText = fs.readFileSync(built.file, 'utf8'),
    manifest = JSON.parse(catalogText);
  const changed = path.join(path.dirname(built.file), 'changed.json');
  const longPreview = structuredClone(manifest);
  const preview = longPreview.modules[0].entries[0];
  preview.type = 'x'.repeat(799) + '😀';
  preview.description = 'd'.repeat(499) + '😀';
  const previewText = canonicalMathJson(longPreview);
  fs.writeFileSync(changed, previewText);
  setContext(changed, mathDigest(previewText));
  compare(['search', '--query', preview.name, '--limit', '1']);
  for (const id of [
    'standard',
    'mathlib',
    'mathlib-4.8',
    'openai-math',
    'openai-math-cartier-reviewed-v1',
    'openai-math-character-reviewed-v1',
  ] as LeanTaskEnvironment[]) {
    const env = getLeanTaskEnvironment(id);
    const raw = canonicalMathJson({
      ...manifest,
      environment: id,
      environmentDigest: env.dependencyDigest,
      toolchain: env.toolchain,
    });
    fs.writeFileSync(changed, raw);
    setContext(changed, mathDigest(raw));
    compare(['get', '--name', 'Demo.Box', '--max-bytes', '1024']);
  }
  for (const [data, reason] of [
    [{ ...manifest, toolchain: 'wrong' }, 'math_library_catalog_environment_changed'],
    [{ ...manifest, modules: [...manifest.modules, ...manifest.modules] }, 'math_library_catalog_duplicate_module'],
    [
      { ...manifest, modules: manifest.modules.map((m: object) => ({ ...m, imports: [file] })) },
      'math_library_catalog_import_cycle',
    ],
  ] as const) {
    const raw = canonicalMathJson(data);
    fs.writeFileSync(changed, raw);
    setContext(changed, mathDigest(raw));
    compare(['search', '--query', 'cube'], reason);
  }
  setContext(built.file, built.digest);
  const object = path.join(path.dirname(built.file), 'objects', mathDigest(source) + '.lean');
  fs.chmodSync(object, 0o600);
  fs.writeFileSync(object, 'tampered');
  compare(['search', '--query', 'Demo.Box']);
  compare(['get', '--name', 'Demo.Box'], 'math_library_catalog_source_changed');
  fs.renameSync(object, object + '.old');
  fs.symlinkSync(object + '.old', object);
  compare(['get', '--name', 'Demo.Box'], 'math_path_invalid');
  const bundled = path.join(root, 'resources/theorem-os-library/release/catalog.json');
  setContext(bundled, mathDigest(fs.readFileSync(bundled)));
  for (const query of [
    '帕塞瓦尔恒等式',
    'the square sum of Fourier coefficients equals the average',
    'TheoremOS.BooleanCube.parseval',
    '望远镜求和',
  ])
    compare(['search', '--query', query, '--limit', '3']);
  console.log('Native library matched the TypeScript worker in ' + count + ' comparisons.');
} finally {
  fs.rmSync(fixture, { recursive: true, force: true });
}
