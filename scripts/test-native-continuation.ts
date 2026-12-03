import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { canonicalMathJson, mathDigest } from '../src/math/mathRuntimeIo';
import { freezeContinuationInput, readContinuationInput } from '../src/solver/continuationInput';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const native = path.resolve(
  process.env.THEOREMOS_TEST_AGENT_BINARY ?? path.join(root, 'target/release/theorem-os-agent'),
);
const legacy = path.join(root, 'scripts/mathematics/readContinuation.ts');
const directory = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'continuation-parity-')));

try {
  const identity = { taskDigest: mathDigest('task'), problemReceiptDigest: mathDigest('problem receipt') };
  const notes = '😀群论\t“quoted”\\\n'.repeat(110);
  const lemma = 'FiniteGroup42Continuous ﬁnite ＦＩＮＩＴＥ e\u0301lément ΟΣ 证明定理 𠀀𠀁 β₂';
  const refs = [
    'α'.repeat(3999) + '😀' + lemma,
    ' ' + ('Nat.add_zero\t' + lemma + ' ').repeat(30),
    'A final paragraph. ' + lemma,
  ].join('\n\n');
  const attachments = [
    { id: 'notes', kind: 'research-notes', text: notes },
    { id: 'ref-a', kind: 'reference', text: refs },
    { id: 'ref-b', kind: 'reference', text: refs },
    { id: 'diag', kind: 'diagnostics', text: '\ufeffDiagnostic.\r\n' + lemma },
  ];
  const input = path.join(directory, 'input.json');
  fs.writeFileSync(
    input,
    JSON.stringify({
      schema: 'theorem-os.continuation-input.v1',
      ...identity,
      attachments: attachments.map(({ id, kind, text }) => {
        const file = id + '.txt';
        fs.writeFileSync(path.join(directory, file), text);
        return {
          id,
          kind,
          path: file,
          bytes: Buffer.byteLength(text),
          sha256: mathDigest(text),
          provenance: { source: 'fixture', evidence: 'recorded-not-replayed' },
        };
      }),
    }),
  );
  const snapshot = freezeContinuationInput(readContinuationInput(input, identity), path.join(directory, 'runtime'));
  const file = path.relative(directory, snapshot.file);
  const args = (mode: string, ...more: string[]) => [mode, '--snapshot', file, '--sha256', snapshot.digest, ...more];
  let count = 0;
  const compare = (argv: string[], error?: string) => {
    const run = (exe: string, prefix: string[]) => {
      const result = spawnSync(exe, [...prefix, ...argv], { cwd: directory, encoding: 'utf8', timeout: 15_000 });
      if (result.error) throw result.error;
      return result;
    };
    const old = run(process.execPath, [legacy]);
    const current = run(native, ['continuation']);
    const label = argv.join(' ').slice(0, 240);
    assert.equal(old.status, error ? 1 : 0, label + '\n' + old.stderr);
    assert.equal(current.status, old.status, label + '\n' + current.stderr);
    assert.equal(current.stderr, old.stderr, label);
    count++;
    if (error) {
      assert.equal(old.stderr.trim(), error, label);
      assert.equal(current.stdout, '', label);
      return;
    }
    const expected = JSON.parse(old.stdout);
    assert.deepEqual(JSON.parse(current.stdout), expected, label);
    const sizeOption = argv.indexOf('--max-bytes');
    if (sizeOption >= 0) assert(Buffer.byteLength(current.stdout) <= Number(argv[sizeOption + 1]), label);
    return expected;
  };

  let offset = 0;
  let joined = '';
  for (;;) {
    const page = compare(args('read', '--id', 'notes', '--offset', String(offset), '--max-bytes', '1024'));
    assert.equal(page.startOffset, offset);
    joined += page.text;
    if (!page.truncated) break;
    assert(page.nextOffset > offset && page.nextOffset <= notes.length);
    offset = page.nextOffset;
  }
  assert.equal(joined, notes);
  compare(args('read', '--id', 'notes', '--offset', String(notes.length)));
  compare(args('read', '--id', 'diag'));
  compare(args('read', '--id', 'notes', '--offset', '1'), 'math_continuation_read_position_invalid');
  compare(args('read', '--id', 'missing'), 'math_continuation_attachment_not_found');
  compare(args('read', '--id', 'notes', '--max-bytes', '1000'), 'math_continuation_read_options_invalid');

  const search = (query: string, ...more: string[]) => args('search', '--query', query, ...more);
  const ranked = compare(search('ﬁnite 42Continuous 证明定理 𠀀𠀁 τέλος ΟΣ élément', '--kind', 'reference'));
  assert(ranked.hits.length > 1);
  for (const hit of ranked.hits) {
    assert.equal(hit.snippet.text, refs.slice(hit.snippet.startOffset, hit.snippet.endOffset));
  }
  compare(search('the and of'));
  compare(
    search(
      'FiniteGroup42Continuous',
      '--query',
      '不存在',
      '--query',
      '定理',
      '--max-bytes',
      '3500',
      '--kind',
      'reference',
      '--kind',
      'diagnostics',
    ),
  );
  compare(search('lam', '--kind', 'unknown'), 'math_continuation_search_options_invalid');
  compare(search('有限'.repeat(700)), 'math_continuation_search_options_invalid');
  compare(
    search('finite', ...Array.from({ length: 7 }, () => ['--query', 'finite']).flat(), '--max-bytes', '1024'),
    'math_continuation_search_budget_too_small',
  );
  compare(
    ['read', '--snapshot', file, '--sha256', mathDigest('other'), '--id', 'notes'],
    'math_continuation_identity_changed',
  );

  // A read of one attachment must validate every pinned body, even an unrelated one.
  const body = path.join(path.dirname(snapshot.file), snapshot.manifest.attachments[3]!.contentPath);
  const original = fs.readFileSync(body);
  const read = args('read', '--id', 'notes');
  fs.chmodSync(body, 0o600);
  compare(read, 'math_continuation_file_not_frozen');
  const replace = (bytes: Buffer) => {
    fs.chmodSync(body, 0o600);
    fs.writeFileSync(body, bytes);
    fs.chmodSync(body, 0o400);
  };
  replace(Buffer.alloc(original.length, 'x'));
  compare(read, 'math_continuation_content_changed');
  replace(Buffer.from([0xff]));
  compare(read, 'math_continuation_invalid_utf8');
  replace(original);
  fs.linkSync(body, body + '.link');
  compare(read, 'math_runtime_integrity');
  fs.unlinkSync(body + '.link');
  fs.renameSync(body, body + '.original');
  fs.symlinkSync(body + '.original', body);
  compare(read, 'math_path_invalid');
  fs.unlinkSync(body);
  fs.renameSync(body + '.original', body);

  const badManifest = (raw: string, expected: string) => {
    const bad = path.join(directory, 'runtime', 'bad.json');
    fs.rmSync(bad, { force: true });
    fs.writeFileSync(bad, raw, { mode: 0o400 });
    compare(['search', '--snapshot', bad, '--sha256', mathDigest(raw), '--query', 'finite'], expected);
  };
  badManifest(canonicalMathJson(snapshot.manifest) + '\n', 'math_continuation_snapshot_invalid');
  badManifest(
    canonicalMathJson({
      ...snapshot.manifest,
      attachments: [snapshot.manifest.attachments[0], snapshot.manifest.attachments[0]],
    }),
    'math_continuation_attachments_invalid',
  );
  console.log(`Native continuation matched the TypeScript CLI in ${count} comparisons.`);
} finally {
  fs.rmSync(directory, { recursive: true, force: true });
}
