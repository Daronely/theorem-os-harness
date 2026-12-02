import { describe, expect, it } from 'vitest';
import {
  answerGoalProgress,
  observeGoalProgress,
  parseGoalProgressDecision,
  resetGoalProgressClock,
  type GoalProgressState,
} from '../src/solver/goalProgress';
import { captureObligationSnapshot } from '../src/solver/obligationProgress';
import { markTaskAcceptance, taskVersion, type TaskRecord } from '../src/solver/tasks';
import { integratedProof } from './helpers/taskProof';

const node = (id: string, kind: 'goal' | 'lemma' = 'lemma', dependsOn: string[] = []): TaskRecord => ({
  task: {
    id,
    kind,
    objective: id,
    dependsOn,
    revision: 1,
    proofPath: 'Main.lean',
    theoremName: id,
    type: '∀ n : Nat, n + 0 = n',
  },
  status: 'pending',
  attempts: 0,
});
const nextCheck = (targetTaskId: string) => ({
  action: 'construction-check' as const,
  targetTaskId,
  objective: 'Check the base case and induction step.',
  expectedEvidence: 'A checked proof or an exact failed induction goal.',
});
const compactProof = (item: TaskRecord) => {
  const digest = taskVersion(item.task),
    proof = integratedProof(item, {
      result: {
        proofPath: item.task.proofPath,
        theoremName: item.task.theoremName,
        statementHash: digest,
        leanStatementHash: digest,
        claim: 'statement',
      },
    });
  delete proof.references;
  return proof;
};
function fixture() {
  const helper = node('helper'),
    goal = node('original', 'goal', ['helper']);
  const tasks = [goal, helper],
    targets = [{ proofPath: 'Main.lean', theoremName: 'original' }];
  let state: GoalProgressState | undefined;
  const observe = (now: number, active: string[] = ['helper']) => {
    const result = observeGoalProgress(state, {
      targets,
      tasks,
      problemReceiptDigest: 'frozen',
      snapshot: captureObligationSnapshot(tasks, { environmentDigest: 'environment' }),
      activeTaskIds: new Set(active),
      now,
      intervalMs: 100,
    });
    state = result.state;
    return result;
  };
  return { tasks, helper, goal, observe, state: () => state! };
}

describe('goal progress observation', () => {
  it('requests one review while a goal path is busy without checked progress', () => {
    const f = fixture();
    f.observe(0);
    expect(f.observe(99).requested).toBe(false);
    expect(f.observe(100).requested).toBe(true);
    const pending = f.state().pending;
    expect(pending?.goalIds).toEqual(['original']);
    expect(f.observe(500).requested).toBe(false);
    expect(f.state().pending).toBe(pending);
    expect(f.state().goals[0].closed).toBe(false);
  });

  it('does not count running labels, idle time or offline downtime', () => {
    const f = fixture();
    f.observe(0);
    f.observe(40, []);
    f.helper.status = 'running';
    expect(f.observe(10_000, []).state.goals[0].activeMs).toBe(40);
    const restored = JSON.parse(JSON.stringify(f.state()));
    resetGoalProgressClock(restored, 20_000);
    const resumed = observeGoalProgress(restored, {
      problemReceiptDigest: 'frozen',
      targets: [{ proofPath: 'Main.lean', theoremName: 'original' }],
      tasks: f.tasks,
      snapshot: captureObligationSnapshot(f.tasks),
      activeTaskIds: new Set(['helper']),
      now: 20_000,
      intervalMs: 100,
    });
    expect(resumed.state.goals[0].activeMs).toBe(40);
    expect(
      observeGoalProgress(resumed.state, {
        problemReceiptDigest: 'frozen',
        targets: [{ proofPath: 'Main.lean', theoremName: 'original' }],
        tasks: f.tasks,
        snapshot: captureObligationSnapshot(f.tasks),
        activeTaskIds: new Set(['helper']),
        now: 20_060,
        intervalMs: 100,
      }).requested,
    ).toBe(true);
  });

  it('ignores description revisions, task renaming, advisory findings and off-path proofs', () => {
    const f = fixture();
    f.observe(0);
    f.goal.task = { ...f.goal.task, id: 'renamed-task', revision: 8, objective: 'New prose' };
    const offPath = node('unrelated');
    integratedProof(offPath);
    f.tasks.push(offPath);
    f.tasks.push({
      ...node('notes'),
      task: { ...node('notes').task, kind: 'research' },
      status: 'completed',
      finding: 'A new note.',
    });
    expect(f.observe(100).requested).toBe(true);
    expect(f.state().pending?.goalIds).toEqual(['renamed-task']);
  });

  it('respects a deliberately paused original goal while shared supporting work continues', () => {
    const f = fixture();
    f.goal.task.status = 'paused';
    f.observe(0);
    expect(f.observe(10_000).requested).toBe(false);
    expect(f.state().goals[0].activeMs).toBe(0);
    f.goal.task.status = 'active';
    f.observe(10_000);
    expect(f.observe(10_100).requested).toBe(true);
  });

  it('restarts only for new relevant checked inputs, preserving seen evidence across loss and replay', () => {
    const f = fixture();
    f.observe(0);
    f.observe(70);
    integratedProof(f.helper);
    expect(f.observe(80).resumed).toEqual(['original']);
    expect(f.state().goals[0].activeMs).toBe(0);
    const proof = f.helper.integratedCheck;
    f.helper.integratedCheck = undefined;
    f.observe(100);
    f.helper.integratedCheck = proof;
    expect(f.observe(150).resumed).toEqual([]);
    // A new receipt id for the same mathematical proof is the same input.
    integratedProof(f.helper, { receiptId: 'replayed-receipt' });
    expect(f.observe(180).requested).toBe(true);
  });

  it('does not restart for a rechecked helper with a new name or objective', () => {
    const f = fixture();
    integratedProof(f.helper);
    f.observe(0);
    f.helper.task = { ...f.helper.task, theoremName: 'same_math_new_name', objective: 'rephrased', revision: 2 };
    integratedProof(f.helper, { receiptId: 'different-receipt' });
    expect(f.observe(100).requested).toBe(true);
  });

  it('records newly reduced checked conditions as progress without accepting the original', () => {
    const f = fixture(),
      premise = node('premise');
    f.tasks.push(premise);
    const proof = integratedProof(f.helper);
    proof.conditions = [{ taskId: premise.task.id, taskDigest: taskVersion(premise.task) }];
    f.observe(0);
    f.observe(80);
    proof.conditions = [];
    expect(f.observe(90).resumed).toEqual(['original']);
    expect(f.state().goals[0]).toMatchObject({ activeMs: 0, closed: false });
    expect(f.observe(190).requested).toBe(true);
  });

  it.each(['environment', undefined])(
    'closes fresh compact goals but reopens restored receipts (environment: %s)',
    environmentDigest => {
      const f = fixture();
      f.observe(0);
      f.observe(100);
      compactProof(f.helper);
      compactProof(f.goal);
      expect(captureObligationSnapshot(f.tasks, { environmentDigest: 'environment' }).goals[0].closed).toBe(false);
      f.observe(110);
      expect(f.state().goals[0]).toMatchObject({ closed: true, active: false, coreFrontier: [], coreActiveMs: 0 });
      expect(f.state().pending).toBeUndefined();
      // JSON cannot retain the current process's acceptance of a metadata-free check.
      const restored = JSON.parse(JSON.stringify({ state: f.state(), tasks: f.tasks }));
      const observe = () =>
        observeGoalProgress(restored.state, {
          problemReceiptDigest: 'frozen',
          targets: [{ proofPath: 'Main.lean', theoremName: 'original' }],
          tasks: restored.tasks,
          snapshot: captureObligationSnapshot(restored.tasks, { environmentDigest }),
          activeTaskIds: new Set<string>(),
          now: 120,
          intervalMs: 100,
        });
      expect(observe().state.goals[0]).toMatchObject({ closed: false, coreFrontier: [{ taskId: 'helper' }] });
      integratedProof(restored.tasks[0], { uses: [restored.tasks[1]], accept: false });
      expect(observe().state.goals[0].closed).toBe(false);
      restored.tasks.forEach(compactProof);
      expect(observe().state.goals[0]).toMatchObject({ closed: true, coreFrontier: [] });
    },
  );

  it.each([
    'task-version',
    'theorem-target',
    'receipt-commit',
    'known-environment',
    'problem-identity',
    'pending-validation',
  ])('does not promote a compact acceptance with a changed %s', change => {
    const f = fixture();
    f.goal.task = { ...f.goal.task, dependsOn: [] };
    const proof = compactProof(f.goal);
    if (change === 'task-version') f.goal.task = { ...f.goal.task, revision: 2 };
    if (change === 'theorem-target') proof.verification.results[0].theoremName = 'another_theorem';
    if (change === 'receipt-commit') proof.verification.results[0].targetCommit = 'another-projection';
    if (change === 'known-environment' || change === 'problem-identity') {
      proof.projection = {
        sourceDigest: 'source',
        environmentDigest: change === 'known-environment' ? 'other' : 'environment',
        problemReceiptDigest: change === 'problem-identity' ? 'another-problem' : 'frozen',
      };
      markTaskAcceptance(proof);
    }
    if (change === 'pending-validation')
      f.goal.pendingValidation = {
        id: 'recheck',
        taskDigest: taskVersion(f.goal.task),
        canonicalCommit: 'canonical',
        environmentDigest: 'environment',
        problemReceiptDigest: 'frozen',
      };
    expect(f.observe(0).state.goals[0]).toMatchObject({ closed: false, coreFrontier: [{ taskId: 'original' }] });
  });

  it('advances beyond fresh compact coordinates while keeping both conditional branches open', () => {
    const f = fixture(),
      forest = node('forest', 'lemma', ['helper']),
      infinite = node('infinite', 'lemma', ['helper']);
    f.tasks.push(forest, infinite);
    f.goal.task = { ...f.goal.task, dependsOn: ['forest', 'infinite'], conditional: true };
    f.observe(0);
    expect(f.state().goals[0].coreFrontier).toMatchObject([{ taskId: 'helper' }]);
    compactProof(f.helper);
    const wrapper = compactProof(f.goal);
    wrapper.conditions = [forest, infinite].map(item => ({ taskId: item.task.id, taskDigest: taskVersion(item.task) }));
    wrapper.projection = { environmentDigest: 'environment', problemReceiptDigest: 'frozen', sourceDigest: 'source' };
    markTaskAcceptance(wrapper);
    f.observe(50);
    expect(f.state().goals[0]).toMatchObject({
      closed: false,
      coreFrontier: [{ taskId: 'forest' }, { taskId: 'infinite' }],
    });
    // Discharging the premises still requires an unconditional check of the original goal.
    compactProof(forest);
    compactProof(infinite);
    f.observe(60);
    expect(f.state().goals[0]).toMatchObject({ closed: false, coreFrontier: [{ taskId: 'original' }] });
    compactProof(f.goal);
    f.observe(70);
    expect(f.state().goals[0]).toMatchObject({ closed: true, coreFrontier: [] });
  });

  it('keeps clocks per frozen goal and one coalesced pending review', () => {
    const f = fixture(),
      second = node('second', 'goal');
    f.tasks.push(second);
    const targets = [f.goal.task, second.task].map(({ proofPath, theoremName }) => ({
      proofPath: proofPath!,
      theoremName: theoremName!,
    }));
    let state: GoalProgressState | undefined;
    const observe = (now: number) => {
      const result = observeGoalProgress(state, {
        problemReceiptDigest: 'frozen',
        targets,
        tasks: f.tasks,
        snapshot: captureObligationSnapshot(f.tasks, { environmentDigest: 'environment' }),
        activeTaskIds: new Set(['helper', 'second']),
        now,
        intervalMs: 100,
      });
      state = result.state;
      return result;
    };
    observe(0);
    integratedProof(f.helper);
    observe(60);
    expect(observe(100).state.pending?.goalIds).toEqual(['second']);
    const result = observe(160);
    expect(result.requested).toBe(false);
    expect(result.nextDelayMs).toBeUndefined();
    expect(
      answerGoalProgress(
        state!,
        {
          id: state!.pending!.id,
          reason: 'Retain this route and check the induction step.',
          nextChecks: [nextCheck('second')],
        },
        160,
      ),
    ).toBe(true);
    expect(observe(160).state.pending?.goalIds).toEqual(['original']);
  });

  it('requires an explicit current review answer and cancels a review on real progress', () => {
    const f = fixture();
    f.observe(0);
    f.observe(100);
    expect(
      answerGoalProgress(f.state(), { id: 'old-review', reason: 'obsolete', nextChecks: [nextCheck('helper')] }, 101),
    ).toBe(false);
    integratedProof(f.helper);
    f.observe(110);
    expect(f.state().pending).toBeUndefined();
    expect(f.state().decisions).toBeUndefined();
    expect(
      parseGoalProgressDecision({
        progressReview: {
          id: 'current',
          reason: 'Keep the proof; verify the base case.',
          nextChecks: [nextCheck('helper')],
        },
      }),
    ).toEqual({ id: 'current', reason: 'Keep the proof; verify the base case.', nextChecks: [nextCheck('helper')] });
    expect(() =>
      parseGoalProgressDecision({ progressReview: { id: 'current', reason: ' ', nextChecks: [nextCheck('helper')] } }),
    ).toThrow('math_plan_progress_review_invalid');
  });
});
