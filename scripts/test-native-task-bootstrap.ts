// Both writers must freeze identical Git objects and accept each other's receipts.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { bootstrapLeanTask, readLeanTaskReceipt, type LeanTaskInput, type LeanTaskReceipt } from '../src/math/leanTask';
import type { nativeProcess } from '../src/math/nativeProcess';
import { writeLibraryHostFixture } from '../tests/helpers/libraryHostFixture';
import { getLeanTaskEnvironment } from '../src/math/leanTaskEnvironment';

const handle = { exports: {} as NonNullable<typeof nativeProcess> };
process.dlopen(handle, path.resolve('target/release/libtheoremos_process.so'));
const native = handle.exports;
const root = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'native-task-bootstrap-')));
const workspace = path.join(root, 'workspace');
const input = {
  source: 'def marker : Nat := 0\ntheorem target₁ : marker = 0 := by sorry\n',
  task: ' Check the target. ',
};
const envDate = '2026-04-10T10:00:00Z';
process.env.GIT_AUTHOR_DATE = process.env.GIT_COMMITTER_DATE = envDate;
delete process.env.THEOREMOS_LIBRARY_HOST_CONFIG;
function compare(input: LeanTaskInput): LeanTaskReceipt {
  const original = bootstrapLeanTask(workspace, input);
  const receiptBytes = fs.readFileSync(original.activeProblemPath);
  assert.deepEqual(native.authenticatedLeanTaskReceipt(original.activeProblemPath, process.env), original);
  fs.rmSync(workspace, { recursive: true });
  const migrated = native.bootstrapLeanTask(workspace, JSON.stringify(input), process.env);
  assert.deepEqual(migrated, original);
  assert.deepEqual(fs.readFileSync(migrated.activeProblemPath), receiptBytes);
  assert.deepEqual(readLeanTaskReceipt(migrated.activeProblemPath), migrated);
  fs.rmSync(workspace, { recursive: true });
  return original;
}
try {
  for (const environment of [
    'standard',
    'mathlib',
    'mathlib-4.8',
    'openai-math',
    'openai-math-cartier-reviewed-v1',
    'openai-math-character-reviewed-v1',
  ] as const) {
    const receipt = compare({ ...input, environment });
    assert.equal(receipt.environmentDigest, getLeanTaskEnvironment(environment).dependencyDigest);
  }
  compare({ ...input, definitionTargets: ['marker'] });
  compare({
    ...input,
    libraryPack: {
      schema: 'theorem-os.library-pack.v1',
      modules: [
        {
          file: 'Submission/Library/Fixture/Extra.lean',
          source: 'namespace Fixture\ndef extra := 1\nend Fixture\n',
          origin: { kind: 'upstream', repository: 'fixture', commit: 'a'.repeat(40), file: 'Fixture/Extra.lean' },
        },
      ],
    },
  });
  const plain = compare({ ...input, libraryPack: null } as unknown as LeanTaskInput);
  const { configPath } = writeLibraryHostFixture(root, [
    { taskId: plain.contract.problemId, selection: { mode: 'mapped', exclusionKeys: ['FixtureTask'] } },
  ]);
  process.env.THEOREMOS_LIBRARY_HOST_CONFIG = configPath;
  compare({ ...input, environment: 'openai-math' });
  for (const invalid of [
    { ...input, unknown: 1 },
    { ...input, source: '\ud800' },
    { ...input, environment: 'openai-math', libraryPack: null },
  ]) {
    assert.throws(() => bootstrapLeanTask(workspace, invalid as LeanTaskInput));
    assert.throws(() => native.bootstrapLeanTask(workspace, JSON.stringify(invalid), process.env));
    assert.ok(!fs.existsSync(workspace));
  }
  console.log(
    'All six environments, definition targets, explicit and host-selected packs produced identical commits and receipt bytes. Both hosts rejected invalid inputs.',
  );
} finally {
  fs.rmSync(root, { recursive: true, force: true });
}
