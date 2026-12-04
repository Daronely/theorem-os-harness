// Compare the legacy pack author, the native CLI, and the bundled host calling Rust.
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { build } from 'esbuild';
import { extractRunLibraryModules, readLibraryPack } from '../src/math/libraryPacks';
const repo = fileURLToPath(new URL('..', import.meta.url));
const tmp = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'theoremos-native-pack-')));
const cli = path.join(repo, 'scripts/mathematics/libraryPack.ts');
const binary = process.env.THEOREMOS_TEST_BINARY ?? path.join(repo, 'target/release/theorem-os');
const addon = process.env.THEOREMOS_TEST_PROCESS_ADDON ?? path.join(repo, 'target/release/libtheoremos_process.so');
const host = path.join(tmp, 'host.cjs'),
  tree = path.join(tmp, 'source'),
  state = path.join(tmp, 'state.json'),
  output = path.join(tmp, 'pack.json'),
  base = path.join(tmp, 'base.json');
const main = 'Submission.lean',
  helper = 'Submission/Helpers.lean',
  file1 = 'Upstream/Basic.lean',
  file2 = 'Upstream/Defs.lean';
const digest = (data: string | Buffer) => createHash('sha256').update(data).digest('hex');
function write(file: string, source: string) {
  fs.mkdirSync(path.dirname(file), { recursive: true });
  fs.writeFileSync(file, source);
}
function git(args: string[]) {
  const proc = spawnSync(
    'git',
    ['-C', tree, '-c', 'user.name=Fixture', '-c', 'user.email=fixture@example.invalid', ...args],
    { encoding: 'utf8' },
  );
  assert.equal(proc.status, 0, proc.stderr);
  return proc.stdout.trim();
}
let checks = 0;
function compare(args: string[], error?: string | RegExp) {
  const results = [
    [process.execPath, cli],
    [binary, 'library-pack'],
    ['node', host],
    [process.execPath, host],
  ].map(([executable, entry]) => {
    fs.rmSync(output, { force: true });
    const result = spawnSync(executable!, [entry!, ...args], { encoding: 'utf8', timeout: 30000 });
    assert.ifError(result.error);
    assert.equal(result.status, error ? 1 : 0, result.stderr);
    if (error) assert.match(result.stderr, typeof error === 'string' ? new RegExp(error) : error);
    return {
      receipt: result.stdout ? JSON.parse(result.stdout) : null,
      pack: fs.existsSync(output) ? fs.readFileSync(output, 'utf8') : null,
      mode: fs.existsSync(output) ? fs.statSync(output).mode & 0o777 : null,
    };
  });
  for (const r of results.slice(1)) assert.deepEqual(r, results[0], args.join(' '));
  checks++;
  return results[0]!;
}
try {
  const runtime = fs.readFileSync(addon);
  const linked = path.join(tmp, 'theoremos-process.node');
  fs.writeFileSync(linked, runtime, { mode: 0o444 });
  await build({
    entryPoints: [cli],
    outfile: host,
    bundle: true,
    platform: 'node',
    format: 'cjs',
    define: { __THEOREMOS_NATIVE_PROCESS_SHA256__: JSON.stringify(digest(runtime)) },
    loader: { '.lean': 'text', '.py': 'text' },
  });
  const handle: { exports: { buildLibraryPack?: (mode: string, input: unknown, env: NodeJS.ProcessEnv) => unknown } } =
    { exports: {} };
  process.dlopen(handle, linked);
  write(
    path.join(tree, 'Lean', main),
    'import Submission.Helpers\nimport Trusted.One\nnamespace Original\ntheorem target : True := True.intro\ntheorem good : True := H.good\ntheorem shadow : True := H.unfinished\nend Original\n',
  );
  write(
    path.join(tree, 'Lean', helper),
    'import Trusted.One\nnamespace H\n/-- 🧮 use later -/\n@[simp]\ntheorem good : True := by trivial\n/-- Remove along with lemma. -/\n@[simp]\ntheorem unfinished : True := by admit\ntheorem uses : True := unfinished\nend H\n',
  );
  const trusted = 'import Trusted.Two\ndef one := 1\n',
    leaf = 'def two := 2\n';
  write(path.join(tree, 'Lean/Trusted/One.lean'), trusted);
  write(path.join(tree, 'Lean/Trusted/Two.lean'), leaf);
  write(
    path.join(tree, file1),
    '/- SPDX-License-Identifier: Apache-2.0 🧮 -/\npublic import Upstream.«Defs»\ntheorem proof : True := helper\n',
  );
  write(path.join(tree, file2), 'theorem helper : True := True.intro\n');
  git(['init', '--quiet']);
  git(['remote', 'add', 'origin', 'https://fixture-user:fixture-pass@example.invalid/demo.git']);
  git(['add', '.']);
  git(['commit', '--quiet', '-m', 'fixture']);
  const commit = git(['rev-parse', 'HEAD']);
  write(path.join(tree, file1), 'unsafe def changed := 1');
  const original = {
    runId: 'historical-fixture',
    worktree: tree,
    environmentDigest: 'b'.repeat(64),
    cooperation: { canonicalCommit: commit },
    problem: {
      projectRelative: 'Lean',
      ownedFiles: [helper, main],
      trustedFiles: { 'Trusted/One.lean': digest(trusted), 'Trusted/Two.lean': digest(leaf) },
      declarations: { [main]: [{ name: 'Original.target' }] },
      receiptDigest: 'c'.repeat(64),
    },
  };
  write(state, JSON.stringify(original));
  const extract = ['extract', '--state', state, '--file', main, '--file', helper, '--file', helper];
  compare(extract, 'math_library_extract_unproved');
  compare([...extract, '--drop-unproved']);
  const made = compare([...extract, '--drop-unproved', '--output', output]);
  assert.equal(made.mode, 0o600);
  assert.equal(made.receipt.requires.length, 2);
  for (const [runtime, entry] of [
    [process.execPath, cli],
    [binary, 'library-pack'],
    ['node', host],
    [process.execPath, host],
  ]) {
    const refused = spawnSync(runtime!, [entry!, ...extract, '--drop-unproved', '--output', output], {
      encoding: 'utf8',
    });
    assert.equal(refused.status, 1);
    assert.match(refused.stderr, /EEXIST/);
    assert.equal(fs.readFileSync(output, 'utf8'), made.pack);
  }
  checks++;
  const built = readLibraryPack(output);
  assert(!built.modules.some(m => m.source.includes('theorem shadow')));
  assert(built.modules.some(m => m.source.includes('theorem good')));
  write(base, made.pack!);
  compare(['inspect', base]);
  compare(['extract', '--state', state, '--file', main, '--drop-unproved'], 'math_library_extract_import_not_selected');
  compare([...extract, '--commit', 'main'], 'math_library_extract_commit_required');
  compare([...extract, '--file', 'Other.lean'], 'math_library_extract_not_owned');
  compare([...extract, '--into', 'lower'], 'math_library_extract_into_invalid');
  const upstream = [
    'upstream',
    '--repo',
    tree,
    '--commit',
    'HEAD',
    '--file',
    file2,
    '--file',
    file1,
    '--into',
    'Compat',
  ];
  const backport = compare([...upstream, '--base', base, '--output', output]);
  assert(backport.pack!.includes('public import Submission.Library.Compat.Upstream.Defs'));
  assert(!backport.pack!.includes('fixture-pass'));
  compare([...upstream, '--commit', '--', '--output', output], /value|ambiguous/i);
  compare([...upstream, '--commit', '-bad'], /value|ambiguous/i);
  compare([...upstream, '--file', '../escape.lean'], 'math_library_upstream_file_invalid');
  compare([...upstream, '--file', 'Missing.lean'], 'math_library_upstream_source_unavailable');
  compare([...upstream, '--commit', 'absent'], 'math_library_upstream_commit_unavailable');
  // The auto-library host calls extract with name overrides and keeps spec targets.
  const input = {
    stateFile: state,
    files: [main, helper],
    keepOriginals: true,
    dropUnproved: true,
    modulePaths: {
      [main]: 'Submission/Library/Auto/ExampleOne.lean',
      [helper]: 'Submission/Library/Auto/ExampleHelpers.lean',
    },
  };
  assert.deepEqual(handle.exports.buildLibraryPack!('extract', input, process.env), extractRunLibraryModules(input));
  checks++;
  write(
    state,
    JSON.stringify({ ...original, problem: { ...original.problem, frozenFiles: { [helper]: 'd'.repeat(64) } } }),
  );
  compare(extract, 'math_library_extract_frozen');
  write(state, '{}');
  compare(extract, 'math_library_extract_state_invalid');
  console.log(`Native library pack passed ${checks} cross-runtime cases`);
} finally {
  fs.rmSync(tmp, { recursive: true, force: true });
}
