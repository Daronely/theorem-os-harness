import { describe, expect, it } from 'vitest';
import type { DeliveryRecord } from '../src/solver/deliveries';
import { canonicalMathJson, mathDigest } from '../src/math/mathRuntimeIo';
import { mathematicalGapSchema, nextCheckSchema, type NextCheck } from '../src/solver/mathematicalGapContract';
import { bindMathematicalGap } from '../src/solver/mathematicalGaps';
import { nextCheckRecordSchema, type NextCheckRecord } from '../src/solver/nextCheckContract';
import type { ProofSearchRecord } from '../src/solver/proofSearchRecords';
import { prepareResearchDelivery } from '../src/solver/researchAdmission';
import { taskVersion, type CooperativeTask, type TaskRecord } from '../src/solver/tasks';

const identity = { problemReceiptDigest: 'a'.repeat(64), environmentDigest: 'b'.repeat(64) };
const goal: CooperativeTask = {
  id: 'original',
  kind: 'goal',
  objective: 'Prove the original goal.',
  proofPath: 'Main.lean',
  theoremName: 'Original.target',
  revision: 0,
  dependsOn: ['helper'],
};
const helper: CooperativeTask = {
  id: 'helper',
  kind: 'lemma',
  objective: 'Prove the scoped membership fact.',
  proofPath: 'Helpers.lean',
  theoremName: 'Helpers.member',
  type: 'True',
  revision: 0,
  dependsOn: ['input'],
};
const input: CooperativeTask = {
  id: 'input',
  kind: 'lemma',
  objective: 'Prove the input.',
  proofPath: 'Helpers.lean',
  theoremName: 'Helpers.input',
  type: 'True',
  revision: 0,
  dependsOn: [],
};
const author: CooperativeTask = {
  id: 'research',
  kind: 'research',
  objective: 'Investigate the missing inference.',
  revision: 0,
  dependsOn: [],
};
const baseCheck = {
  action: 'apply-lemma' as const,
  objective: 'Check the exact application.',
  expectedEvidence: 'An elaboration artifact and the remaining inference.',
  targetTaskId: helper.id,
};
const application = (patch: Partial<Extract<NonNullable<NextCheck['execution']>, { kind: 'application' }>> = {}) => ({
  kind: 'application' as const,
  expression: 'True.intro',
  expectedType: 'True',
  context: { file: helper.proofPath!, declaration: helper.theoremName! },
  ...patch,
});
const search = (patch: Partial<Extract<NonNullable<NextCheck['execution']>, { kind: 'proof-search' }>> = {}) => ({
  kind: 'proof-search' as const,
  taskId: helper.id,
  taskDigest: taskVersion(helper),
  ...patch,
});

function fixture(check: NextCheck = { ...baseCheck, execution: application() }, tasks = [goal, helper, input, author]) {
  const nodes: TaskRecord[] = tasks.map(task => ({ task, status: 'pending', attempts: 0 }));
  const gap = mathematicalGapSchema.parse({
    consumer: { taskId: goal.id, taskDigest: taskVersion(goal) },
    previousGap: 'The membership inference is missing.',
    reduced: 'The construction is stated.',
    remaining: 'Connect the construction to the original target.',
    evidenceScope: 'These tasks and their current inputs.',
    reconsiderWhen: [],
    nextCheck: check,
  });
  const delivery: DeliveryRecord = {
    id: 'gap-1',
    producer: 'author-worker',
    taskId: author.id,
    taskDigest: taskVersion(author),
    kind: 'research',
    status: 'advisory',
    statement: author.objective,
    premises: [],
    dependencies: [],
    remainingObligations: [],
    summary: 'Check one missing inference.',
    evidenceRefs: [],
    createdAt: 1,
    commit: 'c'.repeat(40),
    sourceDigest: 'd'.repeat(64),
    mathematicalGap: gap,
    mathematicalGapScope: bindMathematicalGap(gap, author, { tasks: nodes }, identity),
  };
  return { tasks: nodes, deliveries: [delivery] };
}

function checkpointRecord(): ProofSearchRecord {
  return {
    schema: 'theorem-os.proof-search-record.v1',
    ...identity,
    taskId: helper.id,
    taskDigest: taskVersion(helper),
    sourceDigest: 'e'.repeat(64),
    projectionDigest: 'f'.repeat(64),
    backendDigest: '1'.repeat(64),
    basisDigest: '2'.repeat(64),
    generation: 1,
    workerId: 'helper-owner',
    assignmentKey: 'helper-assignment',
    createdAt: 1,
    checkpoint: { path: '/host/run/proof-search-artifacts/checkpoint.json', digest: '3'.repeat(64) },
    evidence: 'advisory-proof-search',
    proofAcceptance: 'not-accepted',
  };
}

function savedCheck(state: ReturnType<typeof fixture>, seed?: ProofSearchRecord) {
  const delivery = state.deliveries[0]!;
  const check = delivery.mathematicalGap!.nextCheck!;
  const gapScope = delivery.mathematicalGapScope!;
  const target = state.tasks.find(node => node.task.id === helper.id)!.task;
  const worker: CooperativeTask = {
    id: 'saved-check',
    kind: 'research',
    reviewScope: 'feasibility',
    revision: 0,
    dependsOn: [author.id, helper.id, goal.id],
    objective: check.objective,
  };
  const record: NextCheckRecord = {
    id: '2'.repeat(64),
    gapDeliveryId: delivery.id,
    taskId: worker.id,
    taskDigest: taskVersion(worker),
    check,
    scope: {
      ...identity,
      parent: { taskId: author.id, taskDigest: taskVersion(author) },
      target: { taskId: target.id, taskDigest: taskVersion(target) },
      consumer: { taskId: goal.id, taskDigest: taskVersion(goal) },
      dependencies: gapScope.dependencies,
      gapScopeDigest: mathDigest(canonicalMathJson(gapScope)),
      sourceDigest: delivery.sourceDigest,
      sourceCommit: delivery.commit,
      ...(check.execution ? { executionContext: application().context } : {}),
      ...(seed ? { executionBasisDigest: seed.basisDigest } : {}),
    },
    status: 'pending',
    createdAt: 2,
    ...(seed ? { proofSearchSeed: seed } : {}),
  };
  const node: TaskRecord = { task: worker, status: 'pending', attempts: 0, nextCheckId: record.id };
  return { record, node };
}

describe('machine-readable scoped next checks', () => {
  it('keeps legacy checks readable and accepts only the two data-only execution shapes', () => {
    expect(nextCheckSchema.parse(baseCheck)).toEqual(baseCheck);
    expect(nextCheckSchema.parse({ ...baseCheck, execution: application() }).execution).toEqual(application());
    for (const execution of [
      { kind: 'command', command: 'anything' },
      { ...application(), command: 'anything' },
      { ...search(), shell: 'anything' },
      { ...search(), taskDigest: 'old-version' },
      { ...search(), checkpoint: { path: 'checkpoint.json', digest: 'bad-digest' } },
    ])
      expect(nextCheckSchema.safeParse({ ...baseCheck, execution }).success).toBe(false);
    const state = fixture(baseCheck),
      proposed = savedCheck(state);
    expect(proposed.record.scope.executionContext).toBeUndefined();
    expect(nextCheckRecordSchema.parse(JSON.parse(JSON.stringify(proposed.record)))).toEqual(proposed.record);
  });

  it('rejects another declaration, stale task contract and non-lemma search targets through normal admission', () => {
    const state = fixture();
    for (const check of [
      { ...baseCheck, execution: application({ context: { file: 'Other.lean', declaration: helper.theoremName! } }) },
      { ...baseCheck, execution: application({ context: { file: helper.proofPath!, declaration: 'Helpers.other' } }) },
      { ...baseCheck, execution: search({ taskDigest: '0'.repeat(64) }) },
      { ...baseCheck, targetTaskId: goal.id, execution: search({ taskId: goal.id, taskDigest: taskVersion(goal) }) },
    ]) {
      const admission = prepareResearchDelivery(
        {
          kind: 'event',
          value: {
            summary: 'Investigate.',
            mathematicalGap: { ...state.deliveries[0]!.mathematicalGap, nextCheck: check },
          },
        },
        {
          source: author,
          assignment: {
            taskId: author.id,
            taskDigest: taskVersion(author),
            workerId: 'author',
            seedCommit: 'c'.repeat(40),
          },
          ...state,
          identity,
        },
      );
      expect(admission).toMatchObject({
        status: 'rejected',
        code: 'math_delivery_invalid:gap_next_check_target',
        recovery: 'correct-and-resubmit',
      });
    }
  });

  it('resolves a proof-search target without a duplicate targetTaskId and freezes its dependency closure', () => {
    const { targetTaskId: _target, ...check } = baseCheck;
    const state = fixture({ ...check, execution: search() }),
      proposed = savedCheck(state);
    expect(proposed.record.scope.target.taskId).toBe(helper.id);
    expect(proposed.record.scope.dependencies).toEqual([
      { taskId: helper.id, taskDigest: taskVersion(helper) },
      { taskId: input.id, taskDigest: taskVersion(input) },
    ]);
    expect(proposed.record.scope.executionContext).toEqual(application().context);
  });

  it('reads saved proof-search seed references and the separate worker checkpoint identity', () => {
    const retained = checkpointRecord();
    const state = fixture({
      ...baseCheck,
      execution: search({
        basis: retained.basisDigest,
        node: '7'.repeat(64),
        checkpoint: { path: '.lake/proof-search/basis/1.json', digest: retained.checkpoint.digest },
      }),
    });
    const proposed = savedCheck(state, retained);
    const restored = nextCheckRecordSchema.parse(JSON.parse(JSON.stringify(proposed.record)));
    expect(restored.scope.executionBasisDigest).toBe(retained.basisDigest);
    expect(restored.proofSearchSeed).toEqual(retained);
    expect(restored.check.execution).toEqual(
      search({
        basis: retained.basisDigest,
        node: '7'.repeat(64),
        checkpoint: { path: '.lake/proof-search/basis/1.json', digest: retained.checkpoint.digest },
      }),
    );
  });

  it('rejects conditional helper search while retaining advisory application checks', () => {
    const conditional: CooperativeTask = { ...helper, conditional: true };
    const state = fixture({ ...baseCheck, execution: application() }, [goal, conditional, input, author]);
    const check = { ...baseCheck, execution: search({ taskDigest: taskVersion(conditional) }) };
    const admission = prepareResearchDelivery(
      {
        kind: 'event',
        value: {
          summary: 'Investigate.',
          mathematicalGap: { ...state.deliveries[0]!.mathematicalGap, nextCheck: check },
        },
      },
      {
        source: author,
        assignment: {
          taskId: author.id,
          taskDigest: taskVersion(author),
          workerId: 'author',
          seedCommit: 'c'.repeat(40),
        },
        ...state,
        identity,
      },
    );
    expect(admission).toMatchObject({ status: 'rejected', code: 'math_delivery_invalid:gap_next_check_target' });
  });

  it('rejects linking to a historical gap with an execution target private to another group', () => {
    const privateHelper: CooperativeTask = { ...helper, sharing: 'group' };
    const state = fixture({ ...baseCheck, execution: application() }, [goal, privateHelper, input, author]);
    const previous = state.deliveries[0]!;
    const followUp = mathematicalGapSchema.parse({
      ...previous.mathematicalGap,
      nextCheck: undefined,
      previousDeliveryId: previous.id,
    });
    expect(() => bindMathematicalGap(followUp, author, state, identity)).not.toThrow();
    expect(() =>
      bindMathematicalGap(followUp, { ...author, id: 'other-research', groupId: 'other' }, state, identity),
    ).toThrow('math_delivery_invalid:gap_previous');
  });
});
