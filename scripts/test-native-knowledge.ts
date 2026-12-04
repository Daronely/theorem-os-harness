// Read archives published by the legacy writer, and compare the frozen pack and search results.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import os from 'node:os';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { buildTheoremKnowledge, writeTheoremKnowledge, type KnowledgeCandidate } from '../src/solver/theoremKnowledge';
import { mathDigest } from '../src/math/mathRuntimeIo';
import type { KnowledgeRouteFindingCandidate } from '../src/solver/theoremKnowledgeFindings';
import { writePackedKnowledge } from '../src/solver/theoremKnowledgeStore';
import { importAcceptedKnowledge } from '../src/solver/theoremKnowledgeAccepted';
const repo = fileURLToPath(new URL('..', import.meta.url)),
  native = process.env.THEOREMOS_TEST_BINARY ?? path.join(repo, 'target/release/theorem-os');
const ts = path.join(repo, 'scripts/mathematics/theoremKnowledge.ts');
const tmp = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'theoremos-history-')));
const hash = (s: string) => s.repeat(64);
const source =
  'namespace Saved\nlemma zero_add (x : Nat) : 0 + x = x := by simp\nlemma identity (x : Nat) : 0 + x = x := zero_add x\nlemma uses (x : Nat) : 0 + x = x := identity x\nend Saved\n';
const file = 'Submission.lean';
const origins = (problemId: string, env: string, receipt: string) => ({
  kind: 'solver-check' as const,
  problemId,
  source: 'fixture.json',
  sourceDigest: hash('d'),
  environmentDigest: hash(env),
  problemReceiptDigest: hash(receipt),
  receiptIds: [],
});
function row(n: string, refs: string[], problem: string, env: string, receipt: string): KnowledgeCandidate {
  return {
    name: 'Saved.' + n,
    file,
    files: { [file]: source, 'lean-toolchain': 'leanprover/lean4:v4.36.0\n' },
    description: 'historical algebra 齐次 sums',
    type: 'forall (x : Nat), 0 + x = x',
    typeKind: 'closed-task-type',
    kind: 'lemma',
    premises: [],
    dependencies: { statement: [], proof: refs.map(name => ({ file, name })), tasks: [], coverage: 'recorded' },
    provenance: origins(problem, env, receipt),
  };
}
const cases = [
  row('zero_add', [], 'alpha', 'a', 'b'),
  row('identity', ['Saved.zero_add'], 'alpha', 'a', 'b'),
  row('uses', ['Saved.identity', 'Saved.absent'], 'alpha', 'a', 'b'),
  row('identity', [], 'beta', 'b', 'a'),
];
let count = 0;
function compare(args: string[], pre?: () => void, expected?: string, artifacts?: () => unknown) {
  const snapshots: unknown[] = [];
  const a = [
    [process.execPath, ts],
    [native, 'knowledge'],
  ].map(([runtime, entry]) => {
    pre?.();
    const result = spawnSync(runtime!, [entry!, ...args], {
      encoding: 'utf8',
      timeout: 60000,
      maxBuffer: 64 * 1024 * 1024,
      env: { ...process.env, THEOREMOS_LIBRARY_HOST_CONFIG: undefined },
    });
    assert.ifError(result.error);
    assert.equal(result.status, expected ? 1 : 0, result.stderr);
    if (expected) assert.ok(result.stderr.includes(expected), result.stderr);
    if (artifacts) snapshots.push(artifacts());
    return result.stdout;
  });
  assert.equal(a[1], a[0], args.join(' '));
  if (artifacts) assert.deepEqual(snapshots[0], snapshots[1], 'published artifacts');
  count++;
  return a[0] ? JSON.parse(a[0]) : undefined;
}
try {
  const statement = '∀ x : Nat, 0 + x = x';
  const finding: KnowledgeRouteFindingCandidate = {
    evidence: 'recorded-advisory-not-replayed',
    acceptance: 'not-assessed',
    conclusion: 'supporting',
    summary: 'Archived additive identity',
    finding: 'Recorded reasoning',
    notes: 'Archived notes',
    scope: {
      problemId: 'alpha',
      problemReceiptDigest: hash('b'),
      environmentDigest: hash('a'),
      source: { kind: 'lemma', statementKind: 'closed-task-type', statement, premises: [] },
      dependencies: [],
    },
    evidenceRefs: [],
    obstructions: [],
    remainingObligations: [],
    reconsiderWhen: [],
    provenance: {
      source: 'fixture.json',
      sourceDigest: hash('d'),
      runId: 'prior',
      taskId: 'prior-task',
      taskDigest: mathDigest(statement),
      groupId: 'main',
      deliveryId: 'saved',
      sourceCommit: 'c'.repeat(40),
      findingDigest: mathDigest('Recorded reasoning'),
      notesDigest: mathDigest('Archived notes'),
    },
  };
  const base = buildTheoremKnowledge(cases, undefined, [finding]);
  const v1 = path.join(tmp, 'legacy.json'),
    v2 = path.join(tmp, 'packed.json'),
    packed = path.join(tmp, 'new.json');
  writeTheoremKnowledge(v1, base);
  writePackedKnowledge(v2, base);
  for (const catalog of [v1, v2]) {
    const args = ['--catalog', catalog];
    compare(['stats', ...args]);
    compare(['stats', ...args, '--sha256', hash('f')], undefined, 'math_knowledge_identity_changed');
    for (const q of [
      ['--query', 'Saved.identity'],
      ['--query', '_root_.Saved.zero_add'],
      ['--query', '身份'],
      ['--query', 'unknown'],
      ['--query', 'proof', '--goal', '0 + x = x'],
      ['--goal', '∀ x : Nat, 0 + x = x'],
      ['--query', 'Saved.identity', '--environment', hash('b'), '--problem-receipt', hash('a')],
      ['--query', 'Saved.identity', '--problem', 'alpha'],
      ['--query', 'Saved.uses', '--query', 'Saved.zero_add', '--limit', '2'],
      ['--query', 'Saved.identity', '--limit', '1'],
    ])
      compare(['search', ...args, ...q]);
    for (const q of [
      ['--goal', statement, '--problem', 'alpha', '--environment', hash('a'), '--problem-receipt', hash('b')],
      ['--query', 'additive', '--query', 'unrelated', '--environment', hash('b')],
      ['--query', 'additive', '--problem', 'beta'],
    ])
      compare(['search', ...args, '--include-findings', ...q]);
    compare(['search', ...args, '--query', ''], undefined, 'math_knowledge_invalid_query');
    compare(['pack', ...args, '--output', packed], () => {
      fs.rmSync(packed, { force: true });
      fs.rmSync(packed + '.objects', { force: true, recursive: true });
    });
  }
  const output = path.join(tmp, 'built.json'),
    report = path.join(tmp, 'build-report.json');
  const reset = () => {
    for (const file of [output, report, output + '.objects']) fs.rmSync(file, { force: true, recursive: true });
  };
  const digestFile = (f: string) => [path.basename(f), mathDigest(fs.readFileSync(f)), fs.statSync(f).mode & 0o777];
  const publication = () => [
    digestFile(output),
    digestFile(report),
    ...(fs.existsSync(output + '.objects')
      ? fs
          .readdirSync(output + '.objects')
          .sort()
          .map(f => digestFile(path.join(output + '.objects', f)))
      : []),
  ];
  for (const [manifest, format] of [
    ['accepted', 'v1'],
    ['submitted', 'v2'],
  ]) {
    const name = manifest + '.json';
    compare(
      [
        'build',
        '--' + manifest + '-manifest',
        path.join(repo, manifest!, name),
        '--output',
        output,
        '--report',
        report,
        '--format',
        format!,
      ],
      reset,
      undefined,
      publication,
    );
  }
  const input = path.join(tmp, 'manifest'),
    manifest = path.join(input, 'accepted.json');
  fs.mkdirSync(path.join(input, 'task'), { recursive: true });
  fs.writeFileSync(path.join(input, 'task', file), source);
  const record = {
    problem_id: 'stored',
    directory: 'task',
    status: 'official_accepted',
    original_source_commit: 'c'.repeat(40),
    result_url: 'https://example.org/record',
    source_sha256: { [file]: mathDigest(source) },
  };
  fs.writeFileSync(manifest, JSON.stringify([record]));
  for (const previous of [v1, v2]) {
    compare(
      [
        'build',
        '--accepted-manifest',
        manifest,
        '--merge',
        previous,
        '--format',
        'v2',
        '--report',
        report,
        '--output',
        output,
      ],
      reset,
      undefined,
      publication,
    );
  }
  fs.writeFileSync(manifest, JSON.stringify([{ ...record, source_sha256: { [file]: hash('0') } }]));
  compare(
    ['build', '--accepted-manifest', manifest, '--output', output],
    reset,
    'math_knowledge_accepted_source_changed',
  );
  fs.writeFileSync(
    manifest,
    JSON.stringify([
      record,
      { ...record, directory: 'missing', problem_id: 'late', source_sha256: { 'secrets.txt': hash('0') } },
    ]),
  );
  compare(
    ['build', '--accepted-manifest', manifest, '--output', output],
    reset,
    'math_knowledge_accepted_forbidden_path',
  );
  const noTheorems = 'def remembered := true\n';
  fs.writeFileSync(path.join(input, 'task', file), noTheorems);
  fs.writeFileSync(manifest, JSON.stringify([{ ...record, source_sha256: { [file]: mathDigest(noTheorems) } }]));
  compare(
    ['build', '--accepted-manifest', manifest, '--output', output, '--report', report],
    reset,
    undefined,
    publication,
  );
  const historical = importAcceptedKnowledge(path.join(repo, 'accepted/accepted.json'));
  assert(historical.candidates.length > 0);
  const historicalBase = buildTheoremKnowledge(historical.candidates);
  const shipped = path.join(tmp, 'archived-accepted.json');
  const published = writePackedKnowledge(shipped, historicalBase);
  compare(['stats', '--catalog', shipped, '--sha256', published.sha256]);
  for (const query of [historicalBase.entries[0]!.name, 'finite sum', 'equivalence', 'proof']) {
    compare(['search', '--catalog', shipped, '--query', query, '--limit', '3']);
  }
  console.log(
    `Native knowledge passed ${count} archive and search comparisons, including ${historicalBase.entries.length} historical entries`,
  );
} finally {
  fs.rmSync(tmp, { recursive: true, force: true });
}
