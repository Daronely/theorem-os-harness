import { describe, expect, it } from 'vitest';
import { type ResearchWorker } from '../src/solver/modules/organization';
import { originalGoalTaskFocus, readyResearchTasks } from '../src/solver/modules/search';
import { markTaskAcceptance, taskVersion, type RouteRecord, type TaskRecord } from '../src/solver/tasks';
import { buildProofContinuation } from '../src/solver/progress';
import { createTaskConnectionCheck } from '../src/solver/taskConnections';

const node = (id: string, kind: TaskRecord['task']['kind'] = 'lemma', dependsOn: string[] = []): TaskRecord => ({
  task: {
    id,
    kind,
    objective: `Prove ${id}`,
    dependsOn,
    revision: 0,
    ...(['lemma', 'goal'].includes(kind) ? { proofPath: 'Submission.lean', theoremName: id, type: 'True' } : {}),
  },
  status: 'pending',
  attempts: 0,
});
const integrate = (record: TaskRecord) => {
  record.status = 'integrated';
  record.integratedCheck = {
    passed: true,
    taskDigest: taskVersion(record.task),
    conditions: [],
    verification: {
      status: 'kernel_verified',
      targetCommit: 'checked-source',
      results: [{ status: 'kernel_verified', targetCommit: 'checked-source', receiptId: 'fixture-receipt' }],
    },
  } as TaskRecord['integratedCheck'];
  markTaskAcceptance(record.integratedCheck!);
  return record;
};
const ids = (tasks: readonly TaskRecord[]) => tasks.map(record => record.task.id);
const main: RouteRecord = {
  group: { id: 'main', objective: 'Original proof', status: 'active', revision: 0 },
  turns: 0,
};

describe('original-goal frontier priority', () => {
  it('checks a conditional connection once before returning priority to its open premise', () => {
    const unrelated = node('peripheral');
    unrelated.task = { ...unrelated.task, objective: 'Useful for goal and core' };
    const core = node('core'),
      conditional = node('wrapper', 'goal', ['core']);
    conditional.task = { ...conditional.task, conditional: true };
    const tasks = [unrelated, conditional, core];

    expect(ids(readyResearchTasks(tasks))).toEqual(['wrapper', 'peripheral', 'core']);
    conditional.attempts = 3;
    expect(ids(readyResearchTasks(tasks))[0]).toBe('wrapper');
    conditional.assignment = {
      taskId: conditional.task.id,
      taskDigest: taskVersion(conditional.task),
      workerId: 'engineer',
      seedCommit: 'current-seed',
      dependencies: [{ taskId: core.task.id, taskDigest: taskVersion(core.task) }],
    };
    conditional.assignment.connectionCheck = createTaskConnectionCheck(
      conditional.task,
      conditional.assignment,
      tasks,
      { environmentDigest: 'environment', problemReceiptDigest: 'problem' },
    );
    expect(ids(readyResearchTasks(tasks))).toEqual(['peripheral', 'wrapper', 'core']);
    expect(originalGoalTaskFocus(tasks).support.has('peripheral')).toBe(false);
    expect(core.status).toBe('pending');
    expect(conditional.integratedCheck).toBeUndefined();

    const previousDigest = conditional.assignment.taskDigest;
    conditional.task = { ...conditional.task, revision: 1 };
    delete conditional.assignment;
    expect(taskVersion(conditional.task)).not.toBe(previousDigest);
    expect(conditional.attempts).toBe(3);
    expect(ids(readyResearchTasks(tasks))[0]).toBe('wrapper');
  });

  it('recognizes transitive targeted investigations and their separately provable inputs', () => {
    const core = node('core');
    core.status = 'blocked';
    core.attempts = 2;
    const seed = node('seed'),
      collar = node('collar', 'lemma', ['seed']);
    const local = node('local_probe', 'research', ['core']);
    const probe = node('ambient_probe', 'research', ['local_probe', 'collar']);
    const unrelated = node('explore', 'research');
    const tasks = [unrelated, probe, collar, local, seed, core, node('goal', 'goal', ['core'])];
    const focus = originalGoalTaskFocus(tasks);

    expect([...focus.frontier]).toEqual(['core']);
    expect([...focus.targetedResearch].sort()).toEqual(['ambient_probe', 'local_probe']);
    expect(focus.support.has('seed')).toBe(true);
    expect(focus.support.has('collar')).toBe(true);
    expect(focus.proofPath.has('collar')).toBe(false);
    expect(core.status).toBe('blocked');
    expect(core.attempts).toBe(2);
    expect(probe.integratedCheck).toBeUndefined();
  });

  it.each(['research', 'sketch'] as const)(
    'looks through completed %s dependencies to the still unproved original premise',
    kind => {
      const core = node('core');
      const completed = node('completed_finding', kind, ['core']);
      completed.status = 'completed';
      const outer = node('completed_review', 'research', ['completed_finding']);
      outer.status = 'completed';
      const goal = node('goal', 'goal', ['completed_review']);
      goal.task = { ...goal.task, conditional: false };
      const goalProbe = node('goal_probe', 'research', ['goal']);
      const coreProbe = node('core_probe', 'research', ['core']);
      const tasks = [goalProbe, coreProbe, goal, completed, outer, core];
      const focus = originalGoalTaskFocus(tasks);

      expect(readyResearchTasks(tasks)).not.toContain(goal);
      expect([...focus.frontier]).toEqual(['core']);
      expect(buildProofContinuation(tasks).goals[0].frontier).toEqual(['core']);
      expect(focus.proofPath.has('core')).toBe(true);
      expect(focus.support.has('core')).toBe(true);
      expect(focus.targetedResearch.has('core_probe')).toBe(true);
      expect(completed.integratedCheck).toBeUndefined();
      expect(outer.integratedCheck).toBeUndefined();

      integrate(core);
      expect(readyResearchTasks(tasks)).toContain(goal);
      expect([...originalGoalTaskFocus(tasks).frontier]).toEqual(['goal']);
      expect(buildProofContinuation(tasks).goals[0].frontier).toEqual(['goal']);
      expect(originalGoalTaskFocus(tasks).targetedResearch.has('core_probe')).toBe(false);
      expect(goal.integratedCheck).toBeUndefined();
    },
  );

  it('keeps a checked shared interface encapsulated when completed findings consume it', () => {
    const hidden = integrate(node('private_input'));
    const shared = integrate(node('shared', 'lemma', ['private_input']));
    shared.integratedCheck!.references = {
      root: { file: 'Submission.lean', name: 'shared' },
      sourceCommit: 'checked-source',
      environmentDigest: 'environment',
      contextDigest: 'context',
      inputs: [],
      statement: [],
      proof: [{ file: 'Submission.lean', name: 'private_input' }],
      tasks: [{ taskId: hidden.task.id, taskDigest: taskVersion(hidden.task) }],
    };
    const finding = node('finding', 'research', ['shared']);
    finding.status = 'completed';
    const review = node('review', 'sketch', ['finding']);
    review.status = 'completed';
    const goal = node('goal', 'goal', ['review']),
      tasks = [shared, finding, review, goal];
    const focus = originalGoalTaskFocus(tasks);

    expect([...focus.frontier]).toEqual(['goal']);
    expect(focus.proofPath.has('private_input')).toBe(false);
    expect(buildProofContinuation(tasks).goals[0].frontier).toEqual(['goal']);
    expect(buildProofContinuation(tasks).goals[0].missingDependencies).toEqual([]);
    expect(goal.integratedCheck).toBeUndefined();
  });

  it('tracks all unparked OR branches and excludes the inputs of a parked branch', () => {
    const cores = ['a', 'b', 'c'].map(suffix => {
      const record = node(`core_${suffix}`);
      record.status = 'blocked';
      return record;
    });
    const closers = cores.map(record => node(`close_${record.task.id}`, 'lemma', [record.task.id]));
    const goal = node('goal', 'goal');
    goal.alternativeRoutes = cores.map((record, index) => ({
      id: `route_${index}`,
      targetTaskId: 'goal',
      prerequisiteTaskIds: [record.task.id],
      closingTaskId: closers[index].task.id,
    }));
    goal.parkedRoutes = { route_2: ['parked-obstruction'] };
    const probes = cores.map(record => node(`probe_${record.task.id}`, 'research', [record.task.id]));
    const tasks = [...probes.toReversed(), ...cores, ...closers, goal];
    const focus = originalGoalTaskFocus(tasks);

    expect([...focus.frontier].sort()).toEqual(['core_a', 'core_b']);
    expect([...focus.preferred.frontier]).toEqual(['core_a']);
    expect(focus.preferred.support.has('core_b')).toBe(false);
    expect(focus.support.has('core_b')).toBe(true);
    expect([...focus.targetedResearch].sort()).toEqual(['probe_core_a', 'probe_core_b']);
    expect(focus.support.has('core_c')).toBe(false);
    expect(focus.support.has('close_core_c')).toBe(false);
  });

  it('does not spread relevance through a checked shared helper or its other consumers', () => {
    const core = node('core');
    core.status = 'blocked';
    const shared = integrate(node('shared', 'lemma', ['core']));
    const unrelated = node('independent_probe', 'research', ['shared']);
    const targeted = node('targeted_probe', 'research', ['core', 'shared']);
    const tasks = [unrelated, targeted, core, shared, node('goal', 'goal', ['core'])];
    const focus = originalGoalTaskFocus(tasks);

    expect([...focus.targetedResearch]).toEqual(['targeted_probe']);
    expect(focus.support.has('shared')).toBe(true);
    expect(focus.support.has('independent_probe')).toBe(false);
    tasks.splice(tasks.indexOf(targeted), 1);
    expect(originalGoalTaskFocus(tasks).support.has('shared')).toBe(false);
  });

  it('uses a newly checked premise to move from constructing the gap to its original consumer', () => {
    const core = node('core'),
      goal = node('goal', 'goal', ['core']);
    goal.task = { ...goal.task, conditional: false };
    const probe = node('probe', 'research', ['core']);
    const tasks = [probe, goal, core];
    expect([...originalGoalTaskFocus(tasks).targetedResearch]).toEqual(['probe']);

    integrate(core);
    expect([...originalGoalTaskFocus(tasks).frontier]).toEqual(['goal']);
    expect(originalGoalTaskFocus(tasks).targetedResearch.has('probe')).toBe(false);
    integrate(goal);
    expect(originalGoalTaskFocus(tasks).support.size).toBe(0);
  });
});
