import { describe, expect, it } from 'vitest';
import { canonicalMathJson, mathDigest } from '../src/math/mathRuntimeIo';
import {
  recordRouteBlockers,
  refreshRouteBlockers,
  routeBlockerBasis,
  RouteBlockerValidationError,
  validateBlockerProposals,
  type BlockerProposal,
  type RouteBlocker,
} from '../src/solver/routeControl';
import { readyResearchTasks, researchCanAdvance, routeAllowsTask } from '../src/solver/modules/search';
import { markTaskAcceptance, taskVersion, type RouteRecord, type TaskRecord } from '../src/solver/tasks';
import type { TaskProof } from '../src/solver/cooperativeProof';
import { integratedProof } from './helpers/taskProof';

const environment = 'environment',
  problem = 'frozen-problem';
const proposal: BlockerProposal = {
  mechanism: 'missing stable-specific inequality',
  scope: 'the proposed saturation shortcut',
  evidenceRefs: ['local-counterexample'],
};

function node(id: string, dependsOn: string[] = [], kind: TaskRecord['task']['kind'] = 'lemma'): TaskRecord {
  return {
    task: {
      id,
      kind,
      objective: `Prove ${id}`,
      dependsOn,
      revision: 0,
      ...(['lemma', 'goal'].includes(kind)
        ? { theoremName: `Submission.${id}`, proofPath: 'Submission.lean', type: 'True' }
        : {}),
    },
    status: 'pending',
    attempts: 0,
  };
}

function checked(
  item: TaskRecord,
  options: { fresh?: boolean; proofText?: string; environment?: string } = {},
): TaskProof {
  const text = options.proofText ?? 'by trivial',
    { proofPath: file, theoremName: name } = item.task;
  return integratedProof(item, {
    accept: options.fresh !== false,
    receiptId: 'receipt',
    sourceCommit: 'projection',
    environmentDigest: options.environment ?? environment,
    inputs: [{ file: file!, name: name!, digest: text }],
    changes: [{ file: file!, name: name!, after: `theorem ${name!} : ${item.task.type!} := ${text}\n` }],
  });
}

function report(
  records: RouteBlocker[],
  item: TaskRecord,
  tasks: TaskRecord[],
  value: BlockerProposal[] = [proposal],
  at = 10,
) {
  return recordRouteBlockers(
    records,
    validateBlockerProposals(value, item.task, tasks),
    item.task,
    tasks,
    environment,
    problem,
    at,
  );
}

function parked(item: TaskRecord, tasks: TaskRecord[], value: BlockerProposal = proposal) {
  const records: RouteBlocker[] = [];
  report(records, item, tasks, [value], 1);
  report(records, item, tasks, [value], 2);
  refreshRouteBlockers(records, tasks, environment, problem, 3);
  expect(item.routeParking).toEqual([records[0].id]);
  return records;
}

describe('route blocker proposals', () => {
  it('identifies an unrelated reopening input and lists the allowed dependency cone', () => {
    const first = node('first'),
      second = node('second', ['first']),
      target = node('target', ['second']);
    const tasks = [first, second, target, node('unrelated')];
    try {
      validateBlockerProposals(
        [{ ...proposal, reopenOn: [{ kind: 'dependency-checked', taskId: 'unrelated' }] }],
        target.task,
        tasks,
      );
      throw new Error('Expected rejected reopening condition');
    } catch (error) {
      expect(error).toBeInstanceOf(RouteBlockerValidationError);
      expect(error).toMatchObject({
        issues: [{ path: 'blockers[0].reopenOn[0].taskId', message: expect.stringContaining('["first","second"]') }],
      });
      expect((error as Error).message).toContain('task "target"');
    }
    expect(() =>
      validateBlockerProposals(
        [{ ...proposal, reopenOn: [{ kind: 'dependency-checked', taskId: 'first' }] }],
        first.task,
        tasks,
      ),
    ).toThrow('This task has no declared dependencies');
  });

  it('normalizes reports and permits reopen evidence only from the declared dependency cone', () => {
    const root = node('root'),
      intermediate = node('intermediate', ['root']),
      target = node('target', ['intermediate']);
    const unrelated = node('unrelated'),
      tasks = [root, intermediate, target, unrelated];
    const [value] = validateBlockerProposals(
      [{ mechanism: '  missing\n inequality ', scope: ' local   route ' }],
      target.task,
      tasks,
    );
    expect(value).toMatchObject({ mechanism: 'missing inequality', scope: 'local route' });
    expect(value.reopenOn).toEqual([
      { kind: 'contract-changed' },
      { kind: 'environment-changed' },
      { kind: 'dependency-checked', taskId: 'intermediate' },
      { kind: 'dependency-checked', taskId: 'root' },
    ]);
    expect(() =>
      validateBlockerProposals(
        [{ ...proposal, reopenOn: [{ kind: 'dependency-checked', taskId: unrelated.task.id }] }],
        target.task,
        tasks,
      ),
    ).toThrow('math_route_blocker_invalid');
  });

  it.each([
    null,
    {},
    [null],
    [{ ...proposal, scope: '' }],
    [{ ...proposal, scope: 12 }],
    [{ ...proposal, scope: 'x'.repeat(2001) }],
    [{ ...proposal, mechanism: ' ' }],
    [{ ...proposal, evidenceRefs: [42] }],
    [{ ...proposal, reopenOn: [] }],
    [{ ...proposal, reopenOn: [{ kind: 'model-says-resolved' }] }],
    [{ ...proposal, reopenOn: [{ kind: 'dependency-checked' }] }],
    [{ ...proposal, blockerId: 42 }],
    [{ ...proposal, blockerId: 'invented-id' }],
  ])('rejects malformed local scopes and reopening policies (%#)', value => {
    const target = node('target');
    expect(() => validateBlockerProposals(value, target.task, [target])).toThrow('math_route_blocker_invalid');
  });

  it('does not coerce a non-string dependency identifier into a valid reopening condition', () => {
    const input = node('1'),
      target = node('target', ['1']);
    expect(() =>
      validateBlockerProposals([{ ...proposal, reopenOn: [{ kind: 'dependency-checked', taskId: 1 }] }], target.task, [
        input,
        target,
      ]),
    ).toThrow('math_route_blocker_invalid');
  });

  it('handles valid dependency identifiers that coincide with object prototype property names', () => {
    const input = node('__proto__'),
      target = node('target', ['__proto__']),
      tasks = [input, target];
    const basis = routeBlockerBasis(target.task, tasks, environment, problem);
    expect(Object.hasOwn(basis.dependencies, '__proto__')).toBe(true);
    const [value] = validateBlockerProposals([proposal], target.task, tasks);
    expect(value.reopenOn).toContainEqual({ kind: 'dependency-checked', taskId: '__proto__' });
  });
});

describe('local recurrence and parking', () => {
  it('preserves explicitly linked obstruction history across reworded reports and serialization', () => {
    const target = node('target'),
      tasks = [target],
      records: RouteBlocker[] = [];
    report(records, target, tasks);
    const restored: RouteBlocker[] = JSON.parse(JSON.stringify(records));
    report(restored, target, tasks, [
      {
        ...proposal,
        blockerId: records[0].id,
        mechanism: 'The same missing estimate, explained differently',
        scope: 'The same local inference',
      },
    ]);
    expect(restored).toHaveLength(1);
    expect(restored[0]).toMatchObject({ id: records[0].id, count: 2, status: 'parked' });
    const distinct: RouteBlocker[] = JSON.parse(JSON.stringify(records));
    report(distinct, target, tasks, [{ ...proposal, mechanism: 'A different possible obstruction' }]);
    expect(distinct).toHaveLength(2);
    expect(distinct.every(record => record.count === 1)).toBe(true);
  });

  it('validates linked obstruction ownership before mutating a report batch', () => {
    const target = node('target'),
      other = node('other'),
      tasks = [target, other],
      records: RouteBlocker[] = [];
    report(records, other, tasks);
    const before = structuredClone(records);
    expect(() => report(records, target, tasks, [proposal, { ...proposal, blockerId: records[0].id }])).toThrow(
      'math_route_blocker_invalid',
    );
    expect(records).toEqual(before);
    expect(() => report(records, target, tasks, [{ ...proposal, blockerId: 'blocker_' + 'a'.repeat(24) }])).toThrow(
      'math_route_blocker_invalid',
    );
  });

  it('starts a new input record when a linked obstruction has changed contracts or environment', () => {
    const input = node('input'),
      target = node('target', ['input']),
      tasks = [input, target],
      records: RouteBlocker[] = [];
    report(records, target, tasks);
    const blockerId = records[0].id;
    input.task = { ...input.task, type: 'False', revision: 1 };
    report(records, target, tasks, [{ ...proposal, blockerId }]);
    expect(records).toHaveLength(2);
    expect(records[1]).toMatchObject({ count: 1, status: 'open' });
    recordRouteBlockers(
      records,
      validateBlockerProposals([{ ...proposal, blockerId }], target.task, tasks),
      target.task,
      tasks,
      'new-environment',
      problem,
    );
    expect(records).toHaveLength(3);
    expect(records[2]).toMatchObject({ count: 1, status: 'open' });
  });

  it.each(['restored', 'missing', 'invalidated'] as const)(
    'keeps the latest observed basis when an old obstruction ID is reused with a %s receipt',
    receipt => {
      const input = node('input'),
        target = node('target', ['input']),
        tasks = [input, target];
      checked(input);
      const records = parked(target, tasks),
        originalId = records[0].id;
      checked(input, { proofText: 'by exact True.intro' });
      refreshRouteBlockers(records, tasks, environment, problem, 4);
      report(records, target, tasks, [{ ...proposal, blockerId: originalId }], 5);
      const latest = records[1],
        basis = structuredClone(latest.basis);
      if (receipt === 'restored') input.integratedCheck = JSON.parse(JSON.stringify(input.integratedCheck));
      if (receipt === 'missing') {
        delete input.integratedCheck;
        input.status = 'pending';
      }
      if (receipt === 'invalidated')
        input.task = { ...input.task, objective: 'Explain the same exact lemma', revision: 1 };
      report(records, target, tasks, [{ ...proposal, blockerId: originalId }], 6);
      refreshRouteBlockers(records, tasks, environment, problem, 7);
      expect(records).toHaveLength(2);
      expect(records[0]).toMatchObject({ count: 2, status: 'reopened' });
      expect(latest).toMatchObject({ count: 2, status: 'parked', basis });
      expect(target.routeParking).toEqual([latest.id]);
    },
  );

  it.each(['input-contract', 'target-contract', 'environment'] as const)(
    'extends the latest compatible record across a prior %s change without restoring old evidence',
    change => {
      const input = node('input'),
        target = node('target', ['input']),
        tasks = [input, target];
      checked(input);
      const records = parked(target, tasks),
        originalId = records[0].id;
      if (change === 'input-contract') input.task = { ...input.task, type: 'True ∧ True', revision: 1 };
      if (change === 'target-contract')
        target.task = { ...target.task, premises: ['a new exact premise'], revision: 1 };
      const currentEnvironment = change === 'environment' ? 'new-environment' : environment;
      checked(input, { proofText: 'a new checked input proof', environment: currentEnvironment });
      refreshRouteBlockers(records, tasks, currentEnvironment, problem, 4);
      const currentReport = (at: number) =>
        recordRouteBlockers(
          records,
          validateBlockerProposals([{ ...proposal, blockerId: originalId }], target.task, tasks),
          target.task,
          tasks,
          currentEnvironment,
          problem,
          at,
        );
      currentReport(5);
      const latest = records[1],
        basis = structuredClone(latest.basis);
      expect(latest).toMatchObject({ count: 1, status: 'open' });
      input.integratedCheck = JSON.parse(JSON.stringify(input.integratedCheck));
      currentReport(6);
      refreshRouteBlockers(records, tasks, currentEnvironment, problem, 7);
      expect(records).toHaveLength(2);
      expect(records[0]).toMatchObject({ count: 2, status: 'reopened' });
      expect(latest).toMatchObject({ count: 2, status: 'parked', basis });
      expect(target.routeParking).toEqual([latest.id]);
    },
  );

  it('uses observation recency when a previously seen input basis becomes current again', () => {
    const input = node('input'),
      target = node('target', ['input']),
      tasks = [input, target];
    checked(input);
    const records = parked(target, tasks),
      originalId = records[0].id;
    checked(input, { proofText: 'by exact True.intro' });
    refreshRouteBlockers(records, tasks, environment, problem, 4);
    report(records, target, tasks, [{ ...proposal, blockerId: originalId }], 5);
    const laterId = records[1].id;
    checked(input);
    refreshRouteBlockers(records, tasks, environment, problem, 6);
    report(records, target, tasks, [{ ...proposal, blockerId: originalId }], 7);
    input.integratedCheck = JSON.parse(JSON.stringify(input.integratedCheck));
    report(records, target, tasks, [{ ...proposal, blockerId: laterId }], 8);
    expect(records).toHaveLength(2);
    expect(records[0]).toMatchObject({ count: 4, status: 'parked', updatedAt: 8 });
    expect(records[1]).toMatchObject({ count: 1, status: 'reopened' });
  });

  it('counts duplicate proposals in one response once and parks after a second distinct report', () => {
    const target = node('target'),
      tasks = [target],
      records: RouteBlocker[] = [];
    report(records, target, tasks, [proposal, { ...proposal, evidenceRefs: ['second-reference'] }]);
    expect(records).toHaveLength(1);
    expect(records[0]).toMatchObject({ count: 1, status: 'open', evidenceStatus: 'advisory' });
    expect(refreshRouteBlockers(records, tasks, environment, problem)).toEqual([]);
    expect(target.routeParking).toEqual([]);
    report(records, target, tasks);
    refreshRouteBlockers(records, tasks, environment, problem);
    expect(records[0]).toMatchObject({ count: 2, status: 'parked' });
    expect(target.routeParking).toEqual([records[0].id]);
  });

  it('keeps separate advisory obligations separate even when their group and blocker wording match', () => {
    const left = node('left', [], 'research'),
      right = node('right', [], 'research');
    const tasks = [left, right],
      records: RouteBlocker[] = [];
    report(records, left, tasks);
    report(records, right, tasks);
    expect(records).toHaveLength(2);
    expect(records.map(item => [item.taskId, item.count, item.status])).toEqual([
      ['left', 1, 'open'],
      ['right', 1, 'open'],
    ]);
    report(records, left, tasks);
    refreshRouteBlockers(records, tasks, environment, problem);
    expect(left.routeParking).toHaveLength(1);
    expect(right.routeParking).toEqual([]);
  });

  it('preserves recurrence through cosmetic task edits and new advisory references or reopen policies', () => {
    const target = node('target'),
      tasks = [target],
      records: RouteBlocker[] = [];
    report(records, target, tasks);
    const originalPolicy = records[0].reopenOn;
    target.task = {
      ...target.task,
      revision: 4,
      objective: 'Try the same inference in more detail',
      ownerId: 'another-worker',
    };
    report(records, target, tasks, [
      { ...proposal, evidenceRefs: ['new-advisory-note'], reopenOn: [{ kind: 'environment-changed' }] },
    ]);
    expect(records).toHaveLength(1);
    expect(records[0]).toMatchObject({ count: 2, status: 'parked', taskDigest: taskVersion(target.task) });
    expect(records[0].reopenOn).toEqual(originalPolicy);
    expect(records[0].evidenceRefs).toEqual(['local-counterexample', 'new-advisory-note']);
    expect(refreshRouteBlockers(records, tasks, environment, problem)).toEqual([]);
    expect(target.routeParking).toHaveLength(1);
  });

  it('ignores unrelated helpers, whole-file hashes, commits and receipt IDs', () => {
    const input = node('input'),
      target = node('target', ['input']);
    checked(input);
    const tasks = [input, target],
      records: RouteBlocker[] = [];
    report(records, target, tasks);
    const before = routeBlockerBasis(target.task, tasks, environment, problem);
    const extra = node('unrelated');
    checked(extra);
    tasks.push(extra);
    const proof = input.integratedCheck!;
    proof.commit = 'new-canonical';
    proof.sourceDigest = 'changed-whole-file';
    proof.seedCommit = 'new-seed';
    proof.verification.targetCommit = 'new-projection';
    proof.verification.results[0] = {
      ...proof.verification.results[0],
      targetCommit: 'new-projection',
      receiptId: 'new-receipt',
    };
    proof.references!.sourceCommit = 'new-projection';
    proof.references!.contextDigest = 'changed-file-context';
    proof.references!.inputs.push({ file: 'Submission.lean', digest: 'whole-file-changed' });
    proof.changes.push({
      file: 'Submission.lean',
      name: 'Submission.unrelated',
      after: 'theorem unrelated : True := by trivial\n',
    });
    markTaskAcceptance(proof);
    expect(routeBlockerBasis(target.task, tasks, environment, problem)).toEqual(before);
    report(records, target, tasks);
    expect(records).toHaveLength(1);
    expect(records[0].count).toBe(2);
    expect(refreshRouteBlockers(records, tasks, environment, problem)).toEqual([]);
    expect(target.routeParking).toHaveLength(1);
  });

  it('does not treat invalidation from a dependency prose edit as new mathematical evidence', () => {
    const input = node('input'),
      target = node('target', ['input']);
    checked(input);
    const tasks = [input, target],
      records: RouteBlocker[] = [];
    report(records, target, tasks);
    input.task = { ...input.task, revision: 1, objective: 'A clearer explanation of the same exact lemma' };
    report(records, target, tasks);
    expect(records).toHaveLength(1);
    expect(records[0]).toMatchObject({ count: 2, status: 'parked' });
  });

  it('does not reset recurrence when untrusted restored dependency receipts appear between reports', () => {
    const input = node('input'),
      target = node('target', ['input']),
      tasks = [input, target],
      records: RouteBlocker[] = [];
    report(records, target, tasks);
    checked(input, { fresh: false });
    input.integratedCheck = JSON.parse(JSON.stringify(input.integratedCheck));
    report(records, target, tasks);
    expect(records).toHaveLength(1);
    expect(records[0]).toMatchObject({ count: 2, status: 'parked' });
    expect(refreshRouteBlockers(records, tasks, environment, problem)).toEqual([]);
    expect(target.routeParking).toHaveLength(1);
  });

  it('parks only the affected inference and leaves other work schedulable without refuting an original goal', () => {
    const shortcut = node('shortcut', [], 'research'),
      sibling = node('sibling', [], 'research'),
      alternative = node('alternative', [], 'research');
    alternative.task = { ...alternative.task, groupId: 'other' };
    const original = node('original', [], 'goal'),
      tasks = [shortcut, sibling, alternative, original];
    const groups: RouteRecord[] = ['main', 'other'].map(id => ({
      group: { id, objective: id, status: 'active', revision: 0 },
      turns: 0,
    }));
    const records = parked(shortcut, tasks);
    expect(records[0]).toMatchObject({ evidenceStatus: 'advisory', taskId: 'shortcut', status: 'parked' });
    expect(original.status).toBe('pending');
    expect(original.integratedCheck).toBeUndefined();
    expect(routeAllowsTask(shortcut.task, tasks, groups)).toBe(false);
    expect(routeAllowsTask(sibling.task, tasks, groups)).toBe(true);
    expect(routeAllowsTask(alternative.task, tasks, groups)).toBe(true);
    expect(readyResearchTasks(tasks, groups).map(item => item.task.id)).toEqual(['original', 'sibling', 'alternative']);
    expect(researchCanAdvance([shortcut], groups, new Set(['researcher']))).toBe(false);
    expect(researchCanAdvance(tasks, groups, new Set(['researcher']))).toBe(true);
  });

  it('handles cyclic restored dependency plans without recursion failure or inventing progress', () => {
    const left = node('left', ['right']),
      right = node('right', ['left']),
      tasks = [left, right];
    expect(() => routeBlockerBasis(left.task, tasks, environment, problem)).not.toThrow();
    expect(readyResearchTasks(tasks)).toEqual([]);
    expect(researchCanAdvance(tasks, undefined, new Set(['engineer']))).toBe(false);
  });
});

describe('blocker reopening', () => {
  it.each(['research', 'sketch'] as const)(
    'reopens a revised %s question while preserving parking for revision-only edits',
    kind => {
      const target = node('target', [], kind),
        tasks = [target];
      const records = parked(target, tasks);
      target.task = { ...target.task, revision: 1, ownerId: 'another-worker', objective: '  Prove\n target  ' };
      expect(refreshRouteBlockers(records, tasks, environment, problem)).toEqual([]);
      expect(target.routeParking).toEqual([records[0].id]);

      target.task = {
        ...target.task,
        revision: 2,
        objective: 'Determine whether the averaging operator preserves the bounded recovery hypothesis.',
      };
      expect(refreshRouteBlockers(records, tasks, environment, problem)).toEqual([records[0]]);
      expect(records[0]).toMatchObject({ status: 'reopened', reopenedReason: 'contract-changed' });
      expect(target.routeParking).toEqual([]);
      expect(readyResearchTasks(tasks)).toEqual([target]);
    },
  );

  it('reopens legacy advisory blockers once when upgrading to a question-bound contract', () => {
    const target = node('target', [], 'research'),
      tasks = [target],
      records = parked(target, tasks);
    // Previous builds omitted the research question and gave all empty research contracts this basis.
    const legacyContract = mathDigest(canonicalMathJson({ kind: 'research', premises: [] }));
    records[0].basis.contractDigest = mathDigest(
      canonicalMathJson({ problemReceiptDigest: problem, contract: legacyContract, dependencies: [] }),
    );
    expect(refreshRouteBlockers(records, tasks, environment, problem)).toEqual([records[0]]);
    expect(records[0]).toMatchObject({ count: 2, status: 'reopened', reopenedReason: 'contract-changed' });
    expect(target.routeParking).toEqual([]);
    expect(refreshRouteBlockers(JSON.parse(JSON.stringify(records)), tasks, environment, problem)).toEqual([]);
    expect(target.routeParking).toEqual([]);
  });

  it('requires fresh checked local dependency evidence and rejects restored JSON receipts', () => {
    const input = node('input'),
      target = node('target', ['input']),
      tasks = [input, target];
    const records = parked(target, tasks, {
      ...proposal,
      reopenOn: [{ kind: 'dependency-checked', taskId: input.task.id }],
    });
    checked(input, { fresh: false });
    input.integratedCheck = JSON.parse(JSON.stringify(input.integratedCheck));
    expect(refreshRouteBlockers(records, tasks, environment, problem)).toEqual([]);
    expect(records[0].status).toBe('parked');
    expect(target.routeParking).toHaveLength(1);
    markTaskAcceptance(input.integratedCheck!);
    expect(refreshRouteBlockers(records, tasks, environment, problem)).toEqual([records[0]]);
    expect(records[0]).toMatchObject({ status: 'reopened', reopenedReason: 'dependency-checked' });
    expect(target.routeParking).toEqual([]);
  });

  it.each(['conditional', 'stale-task', 'stale-environment', 'failed', 'no-fresh-check'] as const)(
    'does not reopen from a %s dependency receipt',
    invalid => {
      const input = node('input'),
        target = node('target', ['input']),
        tasks = [input, target];
      const records = parked(target, tasks, {
        ...proposal,
        reopenOn: [{ kind: 'dependency-checked', taskId: input.task.id }],
      });
      const proof = checked(input, {
        fresh: false,
        ...(invalid === 'stale-environment' ? { environment: 'old-environment' } : {}),
      });
      if (invalid === 'conditional') proof.conditions = [{ taskId: 'open', taskDigest: 'open-version' }];
      if (invalid === 'stale-task') proof.taskDigest = 'previous-task-version';
      if (invalid === 'failed') proof.passed = false;
      if (invalid !== 'no-fresh-check') markTaskAcceptance(proof);
      expect(refreshRouteBlockers(records, tasks, environment, problem)).toEqual([]);
      expect(target.routeParking).toHaveLength(1);
    },
  );

  it('does not reopen for an unrelated fresh check or for a replay of the same local proof', () => {
    const input = node('input'),
      unrelated = node('unrelated'),
      target = node('target', ['input']);
    checked(input);
    const tasks = [input, unrelated, target],
      records = parked(target, tasks);
    checked(unrelated);
    checked(input);
    expect(refreshRouteBlockers(records, tasks, environment, problem)).toEqual([]);
    expect(target.routeParking).toHaveLength(1);
  });

  it('reopens when a newly checked local dependency actually changes the relevant proof', () => {
    const input = node('input'),
      target = node('target', ['input']);
    checked(input);
    const tasks = [input, target],
      records = parked(target, tasks);
    checked(input, { proofText: 'by exact True.intro' });
    expect(refreshRouteBlockers(records, tasks, environment, problem)).toEqual([records[0]]);
    expect(records[0].reopenedReason).toBe('dependency-checked');
    expect(target.routeParking).toEqual([]);
  });

  it('respects explicit reopen policies for changed contracts and environments', () => {
    const target = node('target'),
      tasks = [target];
    const records = parked(target, tasks, { ...proposal, reopenOn: [{ kind: 'contract-changed' }] });
    expect(refreshRouteBlockers(records, tasks, 'new-environment', problem)).toEqual([]);
    target.task = { ...target.task, premises: ['a genuinely new mathematical premise'] };
    expect(refreshRouteBlockers(records, tasks, environment, problem)).toEqual([records[0]]);
    expect(records[0].reopenedReason).toBe('contract-changed');
    const toolTarget = node('tool_target'),
      toolTasks = [toolTarget];
    const toolRecords = parked(toolTarget, toolTasks, { ...proposal, reopenOn: [{ kind: 'environment-changed' }] });
    expect(refreshRouteBlockers(toolRecords, toolTasks, 'new-environment', problem)).toEqual([toolRecords[0]]);
    expect(toolRecords[0].reopenedReason).toBe('environment-changed');
  });

  it('recognizes a changed dependency contract or frozen problem identity as material', () => {
    const input = node('input'),
      target = node('target', ['input']),
      tasks = [input, target];
    const records = parked(target, tasks);
    input.task = { ...input.task, type: 'True ∧ True' };
    expect(refreshRouteBlockers(records, tasks, environment, problem)).toEqual([records[0]]);
    expect(records[0].reopenedReason).toBe('contract-changed');
    const sameTarget = node('same_target'),
      sameTasks = [sameTarget],
      sameRecords = parked(sameTarget, sameTasks);
    expect(refreshRouteBlockers(sameRecords, sameTasks, environment, 'different-frozen-problem')).toEqual([
      sameRecords[0],
    ]);
  });

  it('supersedes a removed or moved scope and never leaks its parking to another task', () => {
    const target = node('target'),
      sibling = node('sibling'),
      tasks = [target, sibling],
      records = parked(target, tasks);
    target.task = { ...target.task, groupId: 'new-route' };
    expect(refreshRouteBlockers(records, tasks, environment, problem)).toEqual([]);
    expect(records[0].status).toBe('superseded');
    expect(target.routeParking).toEqual([]);
    expect(sibling.routeParking).toEqual([]);
    const removed = node('removed'),
      removable = [removed, sibling],
      removedRecords = parked(removed, removable);
    expect(refreshRouteBlockers(removedRecords, [sibling], environment, problem)).toEqual([]);
    expect(removedRecords[0].status).toBe('superseded');
    expect(sibling.routeParking).toEqual([]);
  });

  it('clears parking for the assigned obligation only after its own fresh unconditional check', () => {
    const target = node('target'),
      tasks = [target],
      records = parked(target, tasks);
    const proof = checked(target, { fresh: false });
    expect(refreshRouteBlockers(records, tasks, environment, problem)).toEqual([]);
    expect(target.routeParking).toHaveLength(1);
    markTaskAcceptance(proof);
    expect(refreshRouteBlockers(records, tasks, environment, problem)).toEqual([records[0]]);
    expect(records[0].reopenedReason).toBe('assigned-obligation-checked');
    expect(target.routeParking).toEqual([]);
  });
});
