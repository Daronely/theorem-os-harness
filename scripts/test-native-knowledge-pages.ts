// Compare each public knowledge read with the hosted implementation on inline and packed catalogs.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { mathDigest } from '../src/math/mathRuntimeIo';
import {
  buildTheoremKnowledge,
  getKnowledgeTheorem,
  writeTheoremKnowledge,
  type KnowledgeCandidate,
} from '../src/solver/theoremKnowledge';
import { readKnowledgeCatalog, writePackedKnowledge } from '../src/solver/theoremKnowledgeStore';
import { getKnowledgeMetadata, type KnowledgeMetadataField } from '../src/solver/theoremKnowledgeMetadata';
import { getKnowledgeSource } from '../src/solver/theoremKnowledgeSource';
import { getKnowledgeConsumers } from '../src/solver/theoremKnowledgeConsumers';
import { getKnowledgeDependencies } from '../src/solver/theoremKnowledgeDependencies';
import {
  getKnowledgeRouteFindingPage,
  type KnowledgeRouteFindingCandidate,
} from '../src/solver/theoremKnowledgeFindings';

const binary = process.env.THEOREMOS_TEST_CLI ?? path.resolve(import.meta.dirname, '../target/release/theorem-os');
const root = fs.mkdtempSync(path.join(os.tmpdir(), 'native-knowledge-pages-'));
try {
  const long = '🧑‍🔬αβ／\"\\'.repeat(380);
  const file = 'Saved.lean';
  const deps = (name: string) => ({ name, file });
  const files = {
    [file]: [
      'namespace Saved',
      'lemma root : True := by trivial',
      'lemma alpha : True := by exact root',
      'lemma βeta : True := by exact root',
      'end Saved',
      'namespace Other',
      'lemma root : True := by trivial',
      'end Other',
      '',
      '-- ' + long,
      '',
    ].join('\n'),
    'Tool.lean': 'namespace Outer\ndef alt := 0\ndef _root_.Top := 0\nend Outer\n',
  };
  const candidate = (name: string, extra: Partial<KnowledgeCandidate> = {}): KnowledgeCandidate => ({
    name: 'Saved.' + name,
    file,
    type: 'True',
    typeKind: 'closed-task-type',
    kind: 'lemma',
    description: long,
    premises: ['Assume the setup.'],
    files,
    dependencies: { statement: [], proof: [], tasks: [], coverage: 'recorded' },
    provenance: {
      kind: 'solver-check',
      source: '/fixture/receipt',
      sourceDigest: 'a'.repeat(64),
      receiptIds: ['test'],
      environmentDigest: 'fixture',
      problemId: 'synthetic',
    },
    ...extra,
  });
  const finding = 'a'.repeat(19) + long,
    notes = 'fixture note';
  const historical: KnowledgeRouteFindingCandidate = {
    evidence: 'recorded-advisory-not-replayed',
    acceptance: 'not-assessed',
    conclusion: 'inconclusive',
    summary: 'Synthetic note',
    finding,
    notes,
    scope: {
      problemId: 'synthetic',
      problemReceiptDigest: 'a'.repeat(64),
      environmentDigest: 'fixture',
      source: { kind: 'research', statement: 'read history', statementKind: 'research-objective', premises: [] },
      dependencies: [],
    },
    evidenceRefs: [],
    obstructions: [],
    remainingObligations: [],
    reconsiderWhen: [],
    provenance: {
      source: '/fixture/receipt',
      sourceDigest: 'a'.repeat(64),
      runId: 'fixture',
      taskId: 'fixture',
      taskDigest: 'a'.repeat(64),
      groupId: 'g',
      deliveryId: 'test',
      sourceCommit: 'b'.repeat(40),
      findingDigest: mathDigest(finding),
      notesDigest: mathDigest(notes),
    },
  };
  const base = buildTheoremKnowledge(
    [
      candidate('root'),
      candidate('alpha', {
        dependencies: {
          statement: [deps('Saved.root')],
          proof: [deps('_root_.Saved.root'), { file: 'Tool.lean', name: 'Outer.alt' }],
          tasks: [],
          coverage: 'recorded',
        },
      }),
      candidate('βeta', {
        premises: [long],
        dependencies: { statement: [], proof: [deps('_root_.Saved.root')], tasks: [], coverage: 'recorded' },
      }),
    ],
    undefined,
    [historical],
  );
  const data = writeTheoremKnowledge(path.join(root, 'v1.json'), base),
    packed = writePackedKnowledge(path.join(root, 'v2.json'), base, data.sha256);
  let checked = 0;
  for (const entry of [data, packed]) {
    const catalog = readKnowledgeCatalog(entry.file, entry.sha256).base;
    const id = catalog.entries.find(e => e.name === 'Saved.root')!.id;
    const aid = catalog.entries.find(e => e.name === 'Saved.alpha')!.id;
    const fid = catalog.routeFindings![0]!.id;
    const check = (command: string, id: string, args: string[], reference: () => unknown) => {
      const native = spawnSync(
        binary,
        ['knowledge', command, '--catalog', entry.file, '--sha256', entry.sha256, '--id', id, ...args],
        {
          encoding: 'utf8',
          env: { PATH: '', HOME: root, TMPDIR: root },
        },
      );
      let expected: unknown;
      try {
        expected = reference();
      } catch (e) {
        assert.notEqual(native.status, 0, command + ' ' + args.join(' '));
        assert.ok(native.stderr.includes((e as Error).message), native.stderr + ' vs ' + (e as Error).message);
        checked++;
        return;
      }
      assert.equal(native.status, 0, native.stderr);
      const tag = command + ' ' + args.join(' ');
      assert.deepEqual(JSON.parse(native.stdout), expected, tag);
      assert.equal(native.stdout, JSON.stringify(expected) + '\n', tag + ' JSON wire');
      checked++;
    };
    for (const src of [undefined, file, 'Tool.lean', 'Missing.lean'])
      check('get', id, src ? ['--source', src] : [], () => getKnowledgeTheorem(catalog, id, src));
    for (const budget of [1024, 3400, 4096, 16000])
      check('get', id, ['--metadata', '--max-bytes', String(budget)], () =>
        getKnowledgeMetadata(catalog, id, { maxBytes: budget }),
      );
    for (const field of [
      'type',
      'description',
      'files',
      'dependencies',
      'relatedVersions',
      'bad-field',
    ] as KnowledgeMetadataField[]) {
      const options = { field, maxBytes: 1024 };
      let offset = 0;
      for (let i = 0; i < 3; i++) {
        check('get', id, ['--metadata', '--field', field, '--offset', String(offset), '--max-bytes', '1024'], () =>
          getKnowledgeMetadata(catalog, id, { ...options, startOffset: offset }),
        );
        if (field !== 'description') break;
        const page = getKnowledgeMetadata(catalog, id, { ...options, startOffset: offset }) as { nextOffset?: number };
        if (page.nextOffset === undefined) break;
        offset = page.nextOffset;
      }
    }
    check('get', id, ['--metadata', '--field', 'description', '--offset', '1'], () =>
      getKnowledgeMetadata(catalog, id, { field: 'description', startOffset: 1 }),
    );
    for (const [name, f] of [
      ['Saved.root', file],
      ['_root_.Saved.root', file],
      ['root', file],
      ['Outer.alt', 'Tool.lean'],
      ['_root_.Top', 'Tool.lean'],
      ['absent', file],
    ] as const) {
      check('source', id, ['--name', name, '--file', f], () => getKnowledgeSource(catalog, id, { file: f, name }));
    }
    for (const startLine of [1, 8, 10, 100000])
      check('source', id, ['--start-line', String(startLine), '--lines', '5', '--max-bytes', '1024'], () =>
        getKnowledgeSource(catalog, id, { startLine, lines: 5, maxBytes: 1024 }),
      );
    for (const offset of [0, 5, files[file]!.indexOf('🧑') + 1, files[file]!.length, files[file]!.length + 1])
      check('source', id, ['--offset', String(offset), '--max-bytes', '1024'], () =>
        getKnowledgeSource(catalog, id, { startOffset: offset, maxBytes: 1024 }),
      );
    for (const depth of [0, 1, 2, 8, 9])
      check('dependencies', aid, ['--depth', String(depth)], () => getKnowledgeDependencies(catalog, aid, { depth }));
    for (const offset of [0, 1, 2, 3])
      for (const budget of [1024, 2400, 16000])
        check('consumers', id, ['--offset', String(offset), '--max-bytes', String(budget)], () =>
          getKnowledgeConsumers(catalog, id, { offset, maxBytes: budget }),
        );
    let startOffset = 0;
    for (let page = 0; page < 3; page++) {
      const options = { startOffset, maxBytes: 1024 };
      check('finding', fid, ['--offset', String(startOffset), '--max-bytes', '1024'], () =>
        getKnowledgeRouteFindingPage(catalog, fid, options),
      );
      const next = getKnowledgeRouteFindingPage(catalog, fid, options).nextOffset;
      if (next === undefined) break;
      startOffset = next;
    }
    check('finding', 'missing', [], () => getKnowledgeRouteFindingPage(catalog, 'missing'));
  }
  console.log('Passed ' + checked + ' native knowledge reads and error comparisons on inline and packed catalogs.');
} finally {
  fs.rmSync(root, { recursive: true, force: true });
}
