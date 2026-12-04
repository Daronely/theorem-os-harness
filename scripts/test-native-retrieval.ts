// Cross-read a native manifest with the shipped TypeScript verifier.
import assert from 'node:assert/strict';
import { inspectLeanDeclarations } from '../src/math/leanSource';
import { build } from 'esbuild';
import { mathDigest } from '../src/math/mathRuntimeIo';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { assertMathRetrievalCorpus, searchMathRetrievalCorpus } from '../src/math/mathRetrievalCorpus';

const root = fileURLToPath(new URL('..', import.meta.url));
const binary = process.env.THEOREMOS_TEST_BINARY ?? path.join(root, 'target/release/theorem-os');
const fixture = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'native-retrieval-')));
const workspace = path.join(fixture, 'workspace');
const packages = path.join(workspace, '.lake/packages');
const shared = path.join(fixture, 'shared');
const pkg = path.join(shared, 'one/lean');
const two = path.join(shared, 'second-package');
const dest = path.join(fixture, 'manifest.json');
const manifest = path.join(workspace, 'lake-manifest.json');
const toolchain = path.join(workspace, 'lean-toolchain');
const source = 'namespace Offline\ntheorem plus_zero (n : Nat) : n + 0 = n := by rfl\nend Offline\n';
function put(file: string, data: string | Buffer) {
  fs.mkdirSync(path.dirname(file), { recursive: true });
  fs.writeFileSync(file, data);
}
let checks = 0;
function launch(native: boolean, scopes: string[]) {
  return spawnSync(
    native ? binary : process.execPath,
    [
      ...(native ? ['freeze-retrieval'] : [path.join(root, 'scripts/mathematics/freezeMathRetrievalCorpus.ts')]),
      '--workspace',
      workspace,
      ...scopes.flatMap(scope => ['--scope', scope]),
      '--output',
      dest,
    ],
    { encoding: 'utf8', timeout: 30000 },
  );
}
function freeze(scopes: string[]) {
  const generated = [false, true].map(native => {
    fs.rmSync(dest, { force: true });
    const out = launch(native, scopes);
    assert.ifError(out.error);
    assert.equal(out.status, 0, out.stderr);
    const bytes = fs.readFileSync(dest);
    assert.equal(fs.statSync(dest).mode & 0o777, 0o400);
    return { receipt: JSON.parse(out.stdout), bytes };
  });
  assert.deepEqual(generated[1], generated[0]);
  checks++;
  return JSON.parse(generated[1]!.bytes.toString());
}
function rejects(scopes: string[], expected?: string) {
  for (const native of [false, true]) {
    const out = launch(native, scopes);
    assert.ifError(out.error);
    assert.equal(out.status, 1, out.stdout);
    if (expected) assert.ok(out.stderr.includes(expected), out.stderr);
  }
  checks++;
}
try {
  fs.mkdirSync(path.dirname(packages), { recursive: true });
  fs.mkdirSync(shared);
  fs.symlinkSync(shared, packages);
  put(toolchain, 'leanprover/lean4:fixture\n');
  put(
    manifest,
    JSON.stringify({
      packages: [
        { name: 'FirstLib', rev: 'r1', url: 'https://github.com/demo/one.git', subDir: 'lean' },
        { name: 'second-package', rev: 'r2' },
      ],
    }),
  );
  put(path.join(pkg, 'lakefile.toml'), '[[lean_lib]]\nname = "Offline"\nsrcDir = "lib/./Lean"\n');
  for (const file of [
    'lib/Lean/Offline/Core.lean',
    'src/😀.lean',
    'src/\uE000.lean',
    'examples/Skip.lean',
    'TESTS.lean',
  ])
    put(path.join(pkg, file), source);
  put(path.join(two, 'Second.lean'), source);
  fs.linkSync(path.join(two, 'Second.lean'), path.join(two, 'Other.lean'));
  fs.symlinkSync(path.join(two, 'Second.lean'), path.join(pkg, 'Linked.lean'));

  const both = freeze(['@demo/one', 'second_package']);
  assertMathRetrievalCorpus(workspace, both);
  assert.deepEqual(
    both.sources.map((s: { sourceModule: string }) => s.sourceModule),
    ['Offline.Core', '😀', '\uE000', 'Other', 'Second'],
  );
  assert.equal(searchMathRetrievalCorpus(workspace, both, 'Offline.plus_zero').totalMatches, 5);
  checks++;
  const lookup = path.join(root, 'scripts/mathematics/searchLean.ts');
  const bundle = path.join(fixture, 'search-lean.js');
  const addon = fs.readFileSync(
    process.env.THEOREMOS_TEST_PROCESS_ADDON ?? path.join(root, 'target/release/libtheoremos_process.so'),
  );
  put(path.join(fixture, 'theoremos-process.node'), addon);
  fs.chmodSync(path.join(fixture, 'theoremos-process.node'), 0o444);
  await build({
    entryPoints: [lookup],
    outfile: bundle,
    bundle: true,
    platform: 'node',
    format: 'cjs',
    logLevel: 'silent',
    define: { __THEOREMOS_NATIVE_PROCESS_SHA256__: JSON.stringify(mathDigest(addon)) },
    loader: { '.lean': 'text', '.py': 'text' },
  });
  const native: {
    exports: { retrievalDeclarations?: (source: string) => ReturnType<typeof inspectLeanDeclarations> };
  } = { exports: {} };
  process.dlopen(native, path.join(fixture, 'theoremos-process.node'));
  const authored = path.join(root, 'resources/theorem-os-library');
  let headers = 0;
  for (const file of fs.readdirSync(authored, { recursive: true, encoding: 'utf8' }).filter(f => f.endsWith('.lean'))) {
    const text = fs.readFileSync(path.join(authored, file), 'utf8');
    const expected = inspectLeanDeclarations(text);
    const actual = native.exports.retrievalDeclarations!(text).map(({ name, kind, startOffset, declarationType }) => ({
      name,
      kind,
      startOffset,
      declarationType,
    }));
    assert.deepEqual(actual, expected, file);
    headers += expected.length;
  }
  const lookupCase = (args: string[], error?: string) => {
    const run = (runtime: string, script: string) => {
      const result = spawnSync(runtime, [script, '--workspace', workspace, '--corpus', dest, ...args], {
        encoding: 'utf8',
        timeout: 30000,
        env: {
          PATH: process.env.PATH,
          HOME: fixture,
          DEEPSCIENTIST_MATH_ENV_FILE: path.join(fixture, 'missing.env'),
          DEEPSCIENTIST_FINANCE_RECEIPT_SECRET: 'retrieval-test',
        },
      });
      assert.ifError(result.error);
      assert.equal(result.status, error ? 1 : 0, result.stderr);
      if (error) assert.ok(result.stderr.includes(error), result.stderr);
      return result.stdout;
    };
    const expected = run(process.execPath, lookup);
    assert.equal(run(binary, 'search-lean'), expected);
    for (const runtime of ['node', process.execPath]) assert.equal(run(runtime, bundle), expected);
    checks++;
    return expected ? JSON.parse(expected) : undefined;
  };
  lookupCase(['--query', 'Offline.plus_zero']);
  const cacheDir = path.join(fixture, 'retrieval-index');
  const stored = fs
    .readdirSync(cacheDir)
    .filter(s => s.endsWith('.json'))
    .map(s => path.join(cacheDir, s));
  assert.ok(stored.length > 0);
  const inode = fs.statSync(stored[0]!).ino;
  lookupCase(['--query', 'Offline.plus_zero']);
  assert.equal(fs.statSync(stored[0]!).ino, inode);
  for (const cacheFile of stored) fs.writeFileSync(cacheFile, JSON.stringify({ payload: '[]', signature: 'bad' }));
  lookupCase(['--query', 'Offline.plus_zero']);
  assert.ok(!fs.readFileSync(stored[0]!, 'utf8').includes('"bad"'));
  lookupCase(['--goal', 'n : Nat\n⊢ n + 0 = n', '--query', 'plus', '--query', 'zero', '--limit', '2']);
  lookupCase(['--query', '#check @_root_.Offline.plus_zero', '--limit', '0x2']);
  lookupCase(['--query=---'], 'math_search_invalid_query');
  lookupCase(['--query', 'absent', '--limit', '0'], 'math_search_invalid_limit');
  lookupCase(['--goal', '  '], 'math_search_invalid_goal');
  lookupCase(['--query', 'absent', '--sha256', mathDigest('changed')], 'math_corpus_identity_changed');
  const first = path.join(pkg, 'lib/Lean/Offline/Core.lean');
  put(first, source + '-- unrelated replacement');
  lookupCase(['--query', 'completely_absent'], 'math_corpus_source_changed');
  put(first, source);
  const changed = path.join(fixture, 'changed.lean');
  fs.renameSync(first, changed);
  fs.symlinkSync(changed, first);
  lookupCase(['--query', 'absent'], 'math_corpus_symlink');
  fs.unlinkSync(first);
  fs.renameSync(changed, first);
  const elsewhere = structuredClone(both);
  elsewhere.packageSourceRoot = shared;
  put(path.join(workspace, '.lake/package-overrides.json'), '{}');
  elsewhere.environment.push({
    path: '.lake/package-overrides.json',
    identity: { path: '.lake/package-overrides.json', bytes: 2, sha256: mathDigest('{}') },
  });
  fs.rmSync(dest);
  put(dest, JSON.stringify(elsewhere));
  lookupCase(['--query', 'plus_zero']);
  fs.rmSync(dest);
  const mathlib = path.join(shared, 'mathlib');
  const initial = fs.readFileSync(manifest);
  put(
    manifest,
    JSON.stringify({ packages: [...JSON.parse(initial.toString()).packages, { name: 'mathlib', rev: 'test' }] }),
  );
  put(
    path.join(mathlib, 'Mathlib/LinearAlgebra/Matrix/Charpoly/Basic.lean'),
    'namespace Matrix\nlemma aeval_self_charpoly (M : Matrix n n R) : aeval M M.charpoly = 0 := by sorry\nend Matrix',
  );
  const primary = path.join(mathlib, 'Patterns.lean');
  const cases = [
    'namespace Finset',
    'variable {α : Type*}',
    'variable (s t : Finset α)',
    '/-- Include this explicit intersection. -/',
    'lemma inter_subset_left : s ∩ t ⊆ s := by sorry',
    'lemma inter_subset_right : s ∩ t ⊆ t := by sorry',
    'end Finset',
    'theorem reverse_sqrt (x : Real) : x = Real.sqrt x := by sorry',
    'theorem forward_sqrt (v : Real) : Real.sqrt v = v := by sorry',
    'namespace Offline',
    'section Inner',
    'open scoped BigOperators',
    'variable {G : Type} [SeminormedAddGroup G]',
    'theorem norm_add_le (a b : G) : ‖a + b‖ ≤ ‖a‖ + ‖b‖ := by sorry',
    'end Inner',
    'end Offline',
    'theorem long : ' + ' '.repeat(20) + 'X'.repeat(792) + '😀Tail := by sorry',
    ...Array.from({ length: 60 }, (_, i) => 'theorem hit_' + i + ' : ' + 'And True '.repeat(130) + 'True := by sorry'),
  ].join('\n');
  put(primary, cases);
  freeze(['mathlib']);
  assert.equal(lookupCase(['--query', '凯莱–哈密顿定理']).results[0].qualifiedName, 'Matrix.aeval_self_charpoly');
  lookupCase(['--query', 'Cayley-Hamilton theorem', '--query', '矩阵满足自己的特征多项式']);
  lookupCase([
    '--query',
    '两个有限集的交集包含于第二个有限集',
    '--query',
    'second finite set contains an intersection',
  ]);
  lookupCase(['--query', 'include explicit intersection']);
  lookupCase(['--goal', 'u : ℝ\n⊢ Real.sqrt u = u']);
  lookupCase(['--goal', 'G : Type\ninst : SeminormedAddGroup G\nx y z : G\n⊢ ‖(x + y) + z‖ ≤ ‖x + y‖ + ‖z‖']);
  lookupCase(['--limit', '64', ...Array.from({ length: 8 }).flatMap(() => ['--query', 'hit'])]);
  const long = lookupCase(['--query', 'long']);
  assert.equal(long.results[0].headerTruncated, true);
  fs.rmSync(dest);
  put(manifest, initial);
  freeze(['@demo/one', 'second_package']);
  const original = fs.readFileSync(dest);
  rejects(['FirstLib']);
  assert.deepEqual(fs.readFileSync(dest), original);
  fs.rmSync(dest);
  freeze(['second_package']);
  freeze(['second_package', 'https://github.com/demo/one.git']);
  fs.rmSync(dest);
  rejects(['missing'], 'installed_corpus_package_missing');
  rejects(['FirstLib', 'FirstLib'], 'installed_corpus_invalid_scopes');
  rejects(['FirstLib', '@demo/one'], 'math_corpus_duplicate_entry');
  rejects(['FirstLib', 'two', 'three'], 'installed_corpus_invalid_scopes');
  fs.rmSync(toolchain);
  rejects(['FirstLib'], 'math_corpus_environment_missing');
  put(toolchain, 'restored');
  put(path.join(pkg, 'Utf8.lean'), Buffer.from([255]));
  rejects(['FirstLib']);
  fs.rmSync(path.join(pkg, 'Utf8.lean'));
  fs.renameSync(path.join(shared, 'one/lean'), path.join(shared, 'real'));
  fs.symlinkSync(path.join(shared, 'real'), path.join(shared, 'one/lean'));
  rejects(['FirstLib'], 'installed_package_source_missing');
  assert.ok(!fs.existsSync(dest));
  console.log(`Native retrieval passed ${checks} fixture comparisons and ${headers} shipped declaration headers`);
} finally {
  fs.rmSync(fixture, { recursive: true, force: true });
}
