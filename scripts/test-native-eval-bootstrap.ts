// Run against local Git objects from the two pinned public benchmark revisions.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { execFileSync, spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { readLeanEvalBootstrapReceipt } from '../src/math/leanEvalBootstrap';
import { LEAN_EVAL_4341_COMMIT, LEAN_EVAL_4341_PROFILE } from '../src/math/leanEvalBenchmark';
import { LEAN_EVAL_BENCHMARK_COMMIT, LEAN_EVAL_REPOSITORY_URL } from '../src/math/leanEvalCatalogAdapter';

import { writeLibraryHostFixture } from '../tests/helpers/libraryHostFixture';
import { readSolverProblem } from '../src/solver/problem';
import { prepareLibraryKnowledge } from '../src/solver/theoremKnowledgeLibrary';
import { mathDigest } from '../src/math/mathRuntimeIo';

if (!process.argv[2]) throw new Error('Pass a public Lean-Eval checkout containing both pinned commits.');
const source = fs.realpathSync(process.argv[2]);
const app = fileURLToPath(new URL('..', import.meta.url));
const addon = { exports: {} as NonNullable<typeof import('../src/math/nativeProcess').nativeProcess> };
process.dlopen(addon, path.join(app, 'target/release/libtheoremos_process.so'));
const root = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'native-eval-bootstrap-')));
const repo = path.join(root, 'benchmark');
const run = (args: string[], cwd = repo) =>
  execFileSync('git', ['-C', cwd, ...args], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] }).trim();
const env: NodeJS.ProcessEnv = {
  ...process.env,
  GIT_AUTHOR_DATE: '2026-01-01T10:00:00Z',
  GIT_COMMITTER_DATE: '2026-01-01T10:00:00Z',
  PATH: root + ':' + process.env.PATH,
  DEEPSCIENTIST_MATH_ENV_FILE: path.join(root, 'math.env'),
};
delete env.THEOREMOS_LIBRARY_HOST_CONFIG;
try {
  fs.mkdirSync(repo);
  fs.writeFileSync(env.DEEPSCIENTIST_MATH_ENV_FILE!, '');
  run(['init', '--quiet']);
  run(['fetch', '--quiet', '--depth=1', source, LEAN_EVAL_BENCHMARK_COMMIT, LEAN_EVAL_4341_COMMIT]);
  run(['remote', 'add', 'origin', LEAN_EVAL_REPOSITORY_URL]);
  const board = {
    generated_at: '2026-11-01T18:30:00Z',
    credits: [{ problem_id: 'another-problem', statement_revision: 1 }],
  };
  const boardFile = path.join(root, 'board.json');
  fs.writeFileSync(boardFile, JSON.stringify(board));
  env.EVAL_FIXTURE_BOARD = boardFile;
  fs.writeFileSync(path.join(root, 'curl'), '#!/bin/sh\nexec /bin/cat "$EVAL_FIXTURE_BOARD"\n', { mode: 0o700 });
  const mock = path.join(root, 'fetch.ts');
  fs.writeFileSync(
    mock,
    'globalThis.fetch = async () => new Response(await Bun.file(process.env.EVAL_FIXTURE_BOARD).text());\n',
  );
  const pack = path.join(root, 'pack.json');
  const module = {
    file: 'Submission/Library/Sample.lean',
    source: 'namespace PublicLibrary\ndef count : Nat := 2\nend PublicLibrary\n',
    origin: { kind: 'upstream', repository: 'fixture', commit: '1'.repeat(40), file: 'Sample.lean' },
  };
  fs.writeFileSync(pack, JSON.stringify({ schema: 'theorem-os.library-pack.v1', modules: [module] }));
  const current = 'annals_absolute_profinite_rigidity';
  const runner = (legacy: boolean, args: string[]) =>
    spawnSync(
      legacy ? process.execPath : path.join(app, 'bin/theorem-os'),
      legacy
        ? ['--preload', mock, path.join(app, 'scripts/mathematics/bootstrapLeanEvalHeldOut.ts'), ...args]
        : ['bootstrap-lean-eval', ...args],
      { env, encoding: 'utf8', timeout: 120_000 },
    );
  const mapped = {
    taskId: 'pascal',
    benchmarkCommit: LEAN_EVAL_4341_COMMIT,
    selection: { mode: 'mapped' as const, exclusionKeys: ['FixtureTask'] },
  };
  const modern = writeLibraryHostFixture(path.join(root, 'modern'), [mapped]);
  const historical = path.join(app, 'tests/fixtures/library-legacy');
  const legacyConfig = path.join(root, 'legacy-config.json');
  fs.writeFileSync(
    legacyConfig,
    JSON.stringify({
      ...modern.config,
      format: 'legacy',
      releaseDirectory: historical,
      sourceLakeManifest: path.join(historical, 'lake-manifest.json'),
      manifestSha256: mathDigest(fs.readFileSync(path.join(historical, 'legacy-library-binding.json'))),
    }),
  );
  const empty = path.join(root, 'empty-config.json');
  fs.writeFileSync(
    empty,
    JSON.stringify({
      ...modern.config,
      tasks: [{ ...mapped, selection: { mode: 'mapped', exclusionKeys: ['EmptyTask'] } }],
    }),
  );
  fs.writeFileSync(path.join(root, 'bun'), '#!/bin/sh\nexit 91\n', { mode: 0o700 });
  const flags = ['--evaluation-mode', 'benchmark', '--benchmark-profile', LEAN_EVAL_4341_PROFILE];
  for (const [label, id, extra, config] of [
    ['current', current, [], null],
    ['pack', 'pascal', [...flags, '--certificate-slots', '2', '--theory-modules', '2', '--library-pack', pack], null],
    ['release', 'pascal', flags, modern.configPath],
    ['legacy', 'pascal', flags, legacyConfig],
    ['no-exclusions', 'pascal', flags, empty],
  ] as const) {
    if (config) {
      env.THEOREMOS_LIBRARY_HOST_CONFIG = config;
      process.env.THEOREMOS_LIBRARY_HOST_CONFIG = config;
    } else {
      delete env.THEOREMOS_LIBRARY_HOST_CONFIG;
      delete process.env.THEOREMOS_LIBRARY_HOST_CONFIG;
    }
    const snapshots = [];
    for (const legacy of [true, false]) {
      const dest = path.join(root, label, legacy ? 'original' : 'rust');
      const result = runner(legacy, ['--repo', repo, '--problem', id, '--workspace', dest, ...extra]);
      assert.equal(result.status, 0, result.stderr);
      const entry = JSON.parse(result.stdout);
      const receipt = readLeanEvalBootstrapReceipt(entry.activeProblemPath);
      assert.equal(receipt.workspaceRoot, dest);
      assert.deepEqual(
        addon.exports.authenticatedLeanEvalReceipt(entry.activeProblemPath, LEAN_EVAL_BENCHMARK_COMMIT, env),
        receipt,
      );
      assert.deepEqual(
        addon.exports.authenticatedSolverProblem(dest, receipt, env),
        readSolverProblem(dest, entry.activeProblemPath),
      );
      if (config) {
        const file = path.join(root, label, (legacy ? 'original' : 'rust') + '-knowledge.json');
        const result = prepareLibraryKnowledge(dest, file);
        if (!result.enabled) throw new Error('Expected hosted library snapshot');
        const args = [
          'knowledge',
          'stats',
          '--workspace',
          dest,
          '--catalog',
          file,
          '--receipt-file',
          entry.receiptPath,
        ];
        const output = spawnSync(path.join(app, 'bin/theorem-os'), args, { env, encoding: 'utf8' });
        assert.equal(output.status, 0, output.stderr);
        assert.equal(JSON.parse(output.stdout).sha256, result.sha256);
      }
      const report = JSON.parse(fs.readFileSync(entry.receiptPath, 'utf8').replaceAll(dest, 'WORKSPACE'));
      delete report.receipt.createdAt;
      assert.ok(!fs.existsSync(path.join(entry.projectRoot, 'Solution.lean')));
      const authority = path.join(dest + '.git', '.deepscientist/math');
      const files = ['official-manifest.json', 'official-manifest.authority.json'].map(name =>
        fs.readFileSync(path.join(authority, name), 'utf8'),
      );
      const ledger = path.join(dest, '.deepscientist/leaderboard.json');
      snapshots.push({
        report,
        commit: run(['rev-parse', 'HEAD'], dest),
        files,
        ledger: fs.existsSync(ledger) ? fs.readFileSync(ledger, 'utf8') : null,
      });
    }
    assert.deepEqual(snapshots[1], snapshots[0], id);
  }
  for (const original of [true, false]) {
    for (const [id, extra, error] of [
      ['pascal', [...flags, '--library-pack', path.join(root, 'absent-pack.json')], /library_host_sources_conflict/],
      ['abel_ruffini', flags, /library_host_task_unmapped/],
    ] as const) {
      const dest = path.join(root, 'unmapped', String(original), id);
      const result = runner(original, ['--repo', repo, '--problem', id, '--workspace', dest, ...extra]);
      assert.notEqual(result.status, 0);
      assert.match(result.stderr, error);
      assert.ok(!fs.existsSync(dest + '.source') && !fs.existsSync(dest + '.git'));
    }
  }
  delete env.THEOREMOS_LIBRARY_HOST_CONFIG;
  delete process.env.THEOREMOS_LIBRARY_HOST_CONFIG;
  board.credits.push({ problem_id: current, statement_revision: 1 });
  fs.writeFileSync(boardFile, JSON.stringify(board));
  const rejected = path.join(root, 'rejected');
  const result = runner(false, ['--repo', repo, '--problem', current, '--workspace', rejected]);
  assert.equal(result.status, 1);
  assert.match(result.stderr, /accepted_credit_exists/);
  assert.ok(!fs.existsSync(rejected + '.source') && !fs.existsSync(rejected + '.git'));
  console.log(
    'Both pinned baselines, receipts, and official manifests matched, including raw, host-selected modern and legacy releases, and a selection without exclusions. Both hosts rejected conflicting and unmapped selections.',
  );
} finally {
  fs.rmSync(root, { recursive: true, force: true });
}
