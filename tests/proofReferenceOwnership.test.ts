import { describe, expect, it } from 'vitest';
import type { TaskProof } from '../src/solver/cooperativeProof';
import { createRecordedTaskSettlement } from '../src/solver/progress';
import type { ProofReferences } from '../src/solver/proofReferences';
import { taskVersion, type TaskRecord } from '../src/solver/tasks';

const helper = 'Submission/Helpers.lean';
const node = (id: string, name = id, dependsOn: string[] = []): TaskRecord => ({
  task: {
    id,
    kind: 'lemma',
    objective: id,
    theoremName: `Submission.Helpers.${name}`,
    type: 'True',
    proofPath: helper,
    dependsOn,
    revision: 0,
  },
  status: 'integrated',
  attempts: 1,
});
const references = (
  record: TaskRecord,
  uses: Partial<Pick<ProofReferences, 'statement' | 'proof'>> = {},
): ProofReferences => ({
  root: { name: record.task.theoremName!, file: record.task.proofPath! },
  statement: [],
  proof: [],
  ...uses,
  sourceCommit: 'checked',
  environmentDigest: 'env',
  contextDigest: 'context',
  inputs: [
    { file: record.task.proofPath!, name: record.task.theoremName!.split('.').at(-1)!, digest: 'root' },
    ...[...(uses.statement ?? []), ...(uses.proof ?? [])].map(reference => ({
      file: reference.file,
      name: reference.name.split('.').at(-1)!,
      digest: 'dependency',
    })),
  ],
});
const proof = (
  record: TaskRecord,
  actualReferences: ProofReferences,
  changes: TaskProof['changes'] = [],
): TaskProof => ({
  commit: 'checked',
  sourceDigest: 'source',
  passed: true,
  taskDigest: taskVersion(record.task),
  seedCommit: 'seed',
  changes,
  references: actualReferences,
  verification: {
    schema: 'deepscientist.mathematics.verification-batch/v1',
    status: 'kernel_verified',
    targetCommit: 'checked',
    sessionId: 'test',
    events: [],
    startedAt: 1,
    checkedAt: 2,
    durationMs: 1,
    results: [{ status: 'kernel_verified', targetCommit: 'checked', receiptId: 'receipt' }],
  },
});
function attach(record: TaskRecord, dependencies: TaskRecord[], actualReferences: ProofReferences) {
  actualReferences.tasks = dependencies.map(({ task }) => ({ taskId: task.id, taskDigest: taskVersion(task) }));
  record.integratedCheck = proof(record, actualReferences);
}

describe('saved proof reference dependencies', () => {
  it.each(['statement', 'proof'] as const)(
    'retains real %s dependencies and rejects a changed dependency version',
    scope => {
      const producer = node('producer'),
        consumer = node('consumer');
      const actualReferences = references(consumer, { [scope]: [{ file: helper, name: producer.task.theoremName! }] });
      attach(consumer, [producer], actualReferences);
      expect(actualReferences.tasks).toEqual([{ taskId: 'producer', taskDigest: taskVersion(producer.task) }]);
      expect(createRecordedTaskSettlement([producer, consumer]).settled(consumer)).toBe(true);
      producer.task = { ...producer.task, revision: producer.task.revision + 1 };
      expect(createRecordedTaskSettlement([producer, consumer]).settled(consumer)).toBe(false);
    },
  );
});
