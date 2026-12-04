import { describe, expect, it } from 'vitest';
import type { TaskProof } from '../src/solver/cooperativeProof';
import { taskDependenciesReady } from '../src/solver/modules/search';
import type { ProofReferences } from '../src/solver/proofReferences';
import { markTaskReferences, taskReferenceDependencies, taskVersion, type TaskRecord } from '../src/solver/tasks';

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
    results: [],
  },
});
function attach(record: TaskRecord, dependencies: TaskRecord[], actualReferences: ProofReferences) {
  actualReferences.tasks = dependencies.map(({ task }) => ({ taskId: task.id, taskDigest: taskVersion(task) }));
  record.integratedCheck = proof(record, actualReferences);
  markTaskReferences(record.integratedCheck);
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
      expect(taskDependenciesReady(consumer.task, [producer, consumer])).toBe(true);
      producer.task = { ...producer.task, revision: producer.task.revision + 1 };
      expect(taskDependenciesReady(consumer.task, [producer, consumer])).toBe(false);
    },
  );

  it('continues to reject cycles formed by actual references', () => {
    const first = node('first'),
      second = node('second'),
      tasks = [first, second];
    attach(first, [second], references(first, { proof: [{ file: helper, name: second.task.theoremName! }] }));
    attach(second, [first], references(second, { statement: [{ file: helper, name: first.task.theoremName! }] }));
    expect(tasks.every(record => !taskDependenciesReady(record.task, tasks))).toBe(true);
  });

  it('preserves the declared dependency fallback for whole-module fingerprints', () => {
    const producer = node('producer'),
      consumer = node('consumer', 'consumer', ['producer']);
    producer.status = 'blocked';
    const actualReferences = references(consumer, {
      proof: [{ file: helper, name: 'Submission.Helpers.generated._proof_1' }],
    });
    actualReferences.inputs.push({ file: helper, digest: 'whole-module' });
    attach(consumer, [], actualReferences);
    expect(taskReferenceDependencies(consumer)).toBeUndefined();
    expect(taskDependenciesReady(consumer.task, [producer, consumer])).toBe(false);
  });

  it('does not let restored reference metadata bypass an unchecked declared dependency', () => {
    const producer = node('producer'),
      consumer = node('consumer', 'consumer', ['producer']);
    producer.status = 'blocked';
    const actualReferences = { ...references(consumer), tasks: [] };
    consumer.integratedCheck = proof(consumer, actualReferences);
    expect(taskReferenceDependencies(consumer)).toBeUndefined();
    expect(taskDependenciesReady(consumer.task, [producer, consumer])).toBe(false);
  });
});
