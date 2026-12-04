import { checkedContinuation } from './helpers/inspectionMarkdownNative';
import { checkedSnapshot } from './helpers/inspectionMarkdownNative';
import { describe, expect, it } from 'vitest';
import {
  buildProofContinuation as referencebuildProofContinuation,
  createRecordedTaskSettlement,
  recordedTaskProofStatus,
} from '../src/solver/progress';
import { markTaskAcceptance, taskVersion, type TaskRecord } from '../src/solver/tasks';
import type { ProofRoute } from '../src/solver/proofRoutes';
import { originalGoalTaskFocus, readyResearchTasks } from '../src/solver/modules/search';
import {
  captureObligationSnapshot as referencecaptureObligationSnapshot,
  diffObligationProgress,
} from '../src/solver/obligationProgress';
import { integratedProof } from './helpers/taskProof';

const buildProofContinuation = checkedContinuation(referencebuildProofContinuation);
const captureObligationSnapshot = checkedSnapshot(referencecaptureObligationSnapshot);

function node(id: string, kind: TaskRecord['task']['kind'] = 'lemma', dependsOn: string[] = []): TaskRecord {
  return {
    task: {
      id,
      kind,
      objective: id,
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
function checked(item: TaskRecord, uses: TaskRecord[] = [], statementOnly = false) {
  return integratedProof(item, {
    uses,
    statementOnly,
    accept: false,
    receiptId: 'receipt',
    sourceCommit: 'projection',
  });
}

describe('recorded proof continuation', () => {
  it('deduplicates a shared mathematical frontier and exposes checked inputs for the consumer', () => {
    const input = node('input'),
      core = node('core', 'lemma', ['input']);
    checked(input);
    const goal1 = node('goal1', 'goal', ['core']),
      goal2 = node('goal2', 'goal', ['core']);
    const report = buildProofContinuation([input, core, goal1, goal2]);
    expect(report.frontier).toEqual([
      {
        taskId: 'core',
        kind: 'lemma',
        status: 'pending',
        control: 'active',
        attempts: 0,
        goalIds: ['goal1', 'goal2'],
        checkedInputs: ['input'],
      },
    ]);
    expect(report.continuationCandidates).toEqual(['core']);
    expect(report.reuse[0]).toMatchObject({
      plannedConsumers: ['core'],
      plannedGoalIds: ['goal1', 'goal2'],
      proofConsumers: [],
    });
    expect(report.goals[0].checkedDependencies).toEqual(['input']);
  });

  it('separates planned use, proof use, statement references and a conditional application', () => {
    const input = node('input');
    checked(input);
    const planned = node('planned', 'goal', ['input']);
    const actual = node('actual', 'lemma');
    checked(actual, [input]);
    const statement = node('statement', 'lemma');
    checked(statement, [input], true);
    const conditional = node('conditional', 'lemma', ['input']);
    const proof = checked(conditional, [input]);
    conditional.status = 'conditional';
    proof.conditions = [{ taskId: 'open', taskDigest: 'open-version' }];
    const report = buildProofContinuation([input, planned, actual, statement, conditional]);
    expect(report.reuse[0]).toMatchObject({
      plannedConsumers: ['planned', 'conditional'],
      proofConsumers: ['actual'],
      statementConsumers: ['statement'],
      conditionalConsumers: ['conditional'],
    });
    expect(report.goals[0].recordedProof).toBe('none');
    expect(report.unconnectedTasks).toEqual(['actual', 'statement', 'conditional']);
  });

  it('excludes stale task versions and environments from recorded reuse', () => {
    const input = node('input');
    checked(input);
    const consumer = node('consumer');
    const proof = checked(consumer, [input]);
    proof.references!.tasks![0].taskDigest = 'old-version';
    expect(buildProofContinuation([input, consumer]).reuse[0].proofConsumers).toEqual([]);
    proof.references!.tasks![0].taskDigest = taskVersion(input.task);
    proof.references!.environmentDigest = 'different-environment';
    expect(
      buildProofContinuation([input, consumer], { environmentDigest: 'environment' }).reuse[0].proofConsumers,
    ).toEqual([]);
    input.task = { ...input.task, revision: 1 };
    expect(recordedTaskProofStatus(input)).toBe('stale');
    expect(buildProofContinuation([input, consumer]).reuse).toEqual([]);
  });

  it('keeps unavailable reference evidence unknown and does not infer consumption from a planned edge', () => {
    const input = node('input');
    delete checked(input).references;
    const consumer = node('consumer', 'goal', ['input']);
    delete checked(consumer).references;
    const report = buildProofContinuation([input, consumer]);
    expect(report.reuse[0].plannedConsumers).toEqual(['consumer']);
    expect(report.reuse[0].proofConsumers).toEqual([]);
    expect(report.referenceCoverageMissing).toEqual(['input', 'consumer']);
    expect(report.evidence).toBe('recorded-not-replayed');
  });

  it('does not settle nominally integrated tasks without matching receipts or close conditional goals', () => {
    const helper = node('helper');
    checked(helper).verification.results = [];
    const goal = node('goal', 'goal', ['helper']);
    const report = buildProofContinuation([helper, goal]);
    expect(report.frontier[0].taskId).toBe('helper');
    expect(report.continuationCandidates).toEqual([]);
    const proof = checked(goal);
    goal.status = 'conditional';
    proof.conditions = [{ taskId: 'helper', taskDigest: taskVersion(helper.task) }];
    expect(buildProofContinuation([helper, goal]).goals[0].recordedProof).toBe('conditional');
  });

  it('reports missing dependencies and respects paused routes without mutating task versions', () => {
    const goal = node('goal', 'goal', ['absent']),
      paused = node('paused', 'goal');
    paused.task = { ...paused.task, groupId: 'other' };
    const before = JSON.stringify([goal, paused]);
    const report = buildProofContinuation([goal, paused], {
      groups: [
        { group: { id: 'main', objective: '', status: 'active', revision: 0 }, turns: 0 },
        { group: { id: 'other', objective: '', status: 'paused', revision: 0 }, turns: 0 },
      ],
    });
    expect(report.goals).toHaveLength(1);
    expect(report.goals[0].missingDependencies).toEqual(['absent']);
    expect(JSON.stringify([goal, paused])).toBe(before);
  });

  it('retains a checked shared wrapper in a scoped view without exposing its private prerequisite', () => {
    const secret = node('private_implementation'),
      shared = node('shared');
    checked(secret);
    checked(shared, [secret]);
    const goal = node('goal', 'goal', ['shared']);
    const report = buildProofContinuation([shared, goal]);
    expect(report.continuationCandidates).toEqual(['goal']);
    expect(report.reuse[0].taskId).toBe('shared');
    expect(JSON.stringify(report)).not.toContain('private_implementation');
  });

  it.each(['research', 'sketch'] as const)(
    'keeps the open core visible through multiple completed %s findings',
    kind => {
      const input = node('input');
      checked(input);
      const core = node('core', 'lemma', ['input']);
      const inner = node('inner', kind, ['core']),
        outer = node('outer', 'research', ['inner']);
      const goal = node('goal', 'goal', ['outer']);
      goal.task = { ...goal.task, conditional: false };
      const tasks = [input, core, inner, outer, goal];
      const before = buildProofContinuation(tasks);
      inner.status = 'completed';
      outer.status = 'completed';
      inner.finding = 'The substantive core estimate is still missing.';
      outer.finding = 'The same estimate remains necessary.';
      const report = buildProofContinuation(tasks);

      expect(before.goals[0].frontier).toEqual(['core']);
      expect(report.goals[0].frontier).toEqual(['core']);
      expect(report.frontier[0]).toMatchObject({ taskId: 'core', checkedInputs: ['input'], goalIds: ['goal'] });
      expect([...originalGoalTaskFocus(tasks).frontier]).toEqual(['core']);
      expect(report.continuationCandidates).toEqual(['core']);
      expect(readyResearchTasks(tasks)).not.toContain(goal);

      checked(core);
      expect(buildProofContinuation(tasks).goals[0].frontier).toEqual(['goal']);
      expect([...originalGoalTaskFocus(tasks).frontier]).toEqual(['goal']);
      expect(readyResearchTasks(tasks)).toContain(goal);
      expect(goal.integratedCheck).toBeUndefined();
    },
  );

  it('retains missing inputs beneath a completed investigation instead of making its consumer ready', () => {
    const input = node('input');
    checked(input);
    const advisory = node('advisory', 'research', ['missing']);
    advisory.status = 'completed';
    const goal = node('goal', 'goal', ['input', 'advisory']),
      tasks = [input, advisory, goal];
    const report = buildProofContinuation(tasks);

    expect(report.goals[0].missingDependencies).toEqual(['missing']);
    expect(report.continuationCandidates).not.toContain('goal');
    expect(createRecordedTaskSettlement(tasks).settled(advisory)).toBe(false);
    expect(readyResearchTasks(tasks)).not.toContain(goal);
  });

  it('fails closed on cyclic completed investigations in a malformed restored graph', () => {
    const input = node('input');
    checked(input);
    const first = node('first', 'research', ['second']),
      second = node('second', 'sketch', ['first']);
    first.status = 'completed';
    second.status = 'completed';
    const goal = node('goal', 'goal', ['input', 'first']),
      tasks = [input, first, second, goal];
    const restored: TaskRecord[] = JSON.parse(JSON.stringify(tasks));
    const { settled } = createRecordedTaskSettlement(restored);

    expect(settled(restored[1])).toBe(false);
    expect(settled(restored[2])).toBe(false);
    expect(buildProofContinuation(restored).continuationCandidates).not.toContain('goal');
    expect(readyResearchTasks(restored).map(item => item.task.id)).not.toContain('goal');
    expect(restored[3].integratedCheck).toBeUndefined();
  });

  it('encapsulates hidden implementation inputs behind checked interfaces even through an advisory chain', () => {
    const secret = node('private_implementation'),
      shared = node('shared', 'lemma', ['private_implementation']);
    checked(secret);
    checked(shared, [secret]);
    const advisory = node('advisory', 'sketch', ['shared']);
    advisory.status = 'completed';
    const goal = node('goal', 'goal', ['advisory']),
      tasks = [shared, advisory, goal];
    const report = buildProofContinuation(tasks);

    expect(report.goals[0].frontier).toEqual(['goal']);
    expect(report.goals[0].missingDependencies).toEqual([]);
    expect(createRecordedTaskSettlement(tasks).settled(advisory)).toBe(true);
    expect([...originalGoalTaskFocus(tasks).frontier]).toEqual(['goal']);
    expect(JSON.stringify(report)).not.toContain('private_implementation');
  });

  it('preserves the actual failed frontier for recovery after completed findings and JSON restoration', () => {
    const core = node('core');
    core.status = 'blocked';
    core.attempts = 2;
    core.feedback = 'The exact construction is still absent after checked attempts.';
    const finding = node('finding', 'research', ['core']),
      review = node('review', 'sketch', ['finding']);
    finding.status = 'completed';
    review.status = 'completed';
    const tasks = [core, finding, review, node('goal', 'goal', ['review'])];
    const restored: TaskRecord[] = JSON.parse(JSON.stringify(tasks));

    expect(buildProofContinuation(restored).frontier).toEqual([
      {
        taskId: 'core',
        kind: 'lemma',
        status: 'blocked',
        control: 'active',
        attempts: 2,
        goalIds: ['goal'],
        checkedInputs: [],
      },
    ]);
    expect(buildProofContinuation(restored).goals[0].frontier).toEqual(['core']);
    expect([...originalGoalTaskFocus(restored).frontier]).toEqual(['core']);
    expect(restored[0].feedback).toBe(core.feedback);
    expect(restored.map(item => item.status)).toEqual(['blocked', 'completed', 'completed', 'pending']);
  });

  it('shares mathematical settlement while preserving parked branches in reports and excluding them from dispatch focus', () => {
    const first = node('first'),
      second = node('second');
    const closeFirst = node('close_first', 'lemma', ['first']),
      closeSecond = node('close_second', 'lemma', ['second']);
    const goal = node('goal', 'goal');
    goal.alternativeRoutes = [
      { id: 'parked', targetTaskId: 'goal', prerequisiteTaskIds: ['first'], closingTaskId: 'close_first' },
      { id: 'active', targetTaskId: 'goal', prerequisiteTaskIds: ['second'], closingTaskId: 'close_second' },
    ];
    goal.parkedRoutes = { parked: ['local-obstruction'] };
    const tasks = [first, second, closeFirst, closeSecond, goal];

    expect(buildProofContinuation(tasks).goals[0].frontier).toEqual(['first', 'second']);
    expect([...originalGoalTaskFocus(tasks).frontier]).toEqual(['second']);
    expect(buildProofContinuation(tasks).goals[0].alternatives![0]).toMatchObject({ parkedBy: ['local-obstruction'] });
  });

  it('excludes a parked ready branch from continuation candidates while preserving mathematical alternatives', () => {
    const input = node('input'),
      closing = node('closing', 'lemma', ['input']);
    const otherInput = node('other_input'),
      otherClosing = node('other_closing', 'lemma', ['other_input']);
    const goal = node('goal', 'goal'),
      tasks = [input, closing, otherInput, otherClosing, goal];
    const route: ProofRoute = {
      id: 'first',
      targetTaskId: goal.task.id,
      prerequisiteTaskIds: [input.task.id],
      closingTaskId: closing.task.id,
    };
    const other: ProofRoute = {
      id: 'other',
      targetTaskId: goal.task.id,
      prerequisiteTaskIds: [otherInput.task.id],
      closingTaskId: otherClosing.task.id,
    };
    goal.alternativeRoutes = [route, other];
    markTaskAcceptance(checked(input));
    markTaskAcceptance(checked(closing, [input]));
    goal.parkedRoutes = { first: ['local-blocker'] };
    const report = buildProofContinuation(tasks, { environmentDigest: 'environment' });
    expect(report.goals[0].alternatives).toEqual([
      { routeId: 'first', frontier: [], missingDependencies: [], parkedBy: ['local-blocker'] },
      { routeId: 'other', frontier: ['other_input'], missingDependencies: [], parkedBy: [] },
    ]);
    expect(report.continuationCandidates).not.toContain('goal');
    expect(readyResearchTasks(tasks)).not.toContain(goal);
    markTaskAcceptance(checked(otherInput));
    markTaskAcceptance(checked(otherClosing, [otherInput]));
    const unblockedAlternative = buildProofContinuation(tasks, { environmentDigest: 'environment' });
    expect(unblockedAlternative.continuationCandidates).toContain('goal');
    expect(readyResearchTasks(tasks)).toContain(goal);
    goal.parkedRoutes.other = ['other-blocker'];
    expect(buildProofContinuation(tasks).continuationCandidates).not.toContain('goal');
    expect(readyResearchTasks(tasks)).not.toContain(goal);
  });

  it('keeps a parked branch unmet frontier visible and reports its parking separately from mathematical movement', () => {
    const input = node('input'),
      closing = node('closing', 'lemma', ['input']),
      goal = node('goal', 'goal');
    const route: ProofRoute = {
      id: 'route',
      targetTaskId: 'goal',
      prerequisiteTaskIds: ['input'],
      closingTaskId: 'closing',
    };
    goal.alternativeRoutes = [route];
    const tasks = [input, closing, goal];
    const before = captureObligationSnapshot(tasks, { environmentDigest: 'environment' });
    goal.parkedRoutes = { route: ['blocker'] };
    const report = buildProofContinuation(tasks),
      after = captureObligationSnapshot(tasks, { environmentDigest: 'environment' });
    expect(report.goals[0].frontier).toEqual(['input']);
    expect(report.goals[0].alternatives![0]).toMatchObject({ frontier: ['input'], parkedBy: ['blocker'] });
    expect(after.goals[0].alternatives![0].parkedBy).toEqual(['blocker']);
    expect(after.routes[0].parkedBy).toEqual(['blocker']);
    const change = diffObligationProgress(before, after)!;
    expect(change.goalFrontiers).toEqual([]);
    expect(change.obligations.closed).toEqual([]);
    expect(change.routes[0].after!.parkedBy).toEqual(['blocker']);
  });
});
