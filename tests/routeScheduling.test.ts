import { plannedTaskDependencyIds } from '../src/solver/modules/search';
import { describe, expect, it } from 'vitest';
import type { SolverProblem } from '../src/solver/problem';
import { describeProofRoutes, type ProofRoute } from '../src/solver/proofRoutes';
import { parseCooperationPlan, taskVersion, type CooperativeTask, type TaskRecord } from '../src/solver/tasks';
import { integratedProof } from './helpers/taskProof';

const problem = {
  ownedFiles: ['Submission.lean'],
  targets: [{ theoremName: 'Submission.goal', proofPath: 'Submission.lean' }],
  declarations: { 'Submission.lean': [{ name: 'Submission.goal' }] },
} as unknown as SolverProblem;

function node(id: string, kind: CooperativeTask['kind'] = 'lemma', dependsOn: string[] = []): TaskRecord {
  return {
    task: {
      id,
      kind,
      objective: id,
      dependsOn,
      revision: 0,
      ...(['lemma', 'goal'].includes(kind) ? { proofPath: 'Submission.lean', theoremName: `Submission.${id}` } : {}),
      ...(kind === 'lemma' ? { type: 'True' } : {}),
    },
    status: 'pending',
    attempts: 0,
  };
}
function checked(item: TaskRecord, uses: TaskRecord[] = []) {
  return integratedProof(item, { uses });
}
function fixture() {
  const a = node('a'),
    closeA = node('close_a', 'lemma', ['a']),
    b = node('b'),
    c = node('c');
  const closeB = node('close_b', 'lemma', ['b', 'c']),
    goal = node('goal', 'goal');
  const routes: ProofRoute[] = [
    { id: 'a_route', targetTaskId: 'goal', prerequisiteTaskIds: ['a'], closingTaskId: 'close_a' },
    { id: 'b_route', targetTaskId: 'goal', prerequisiteTaskIds: ['b', 'c'], closingTaskId: 'close_b' },
  ];
  goal.alternativeRoutes = routes;
  return { a, b, c, closeA, closeB, goal, routes, tasks: [a, closeA, b, c, closeB, goal] };
}

describe('recorded alternative routes', () => {
  it('reorders an unready pending branch by evidence while preserving an active assignment', () => {
    const { b, goal, tasks } = fixture();
    goal.assignment = {
      taskId: goal.task.id,
      taskDigest: taskVersion(goal.task),
      workerId: 'engineer',
      seedCommit: 'saved-draft',
      routeId: 'a_route',
    };
    checked(b);
    expect(plannedTaskDependencyIds(goal, tasks)).toEqual(['b', 'c', 'close_b']);
    goal.status = 'running';
    expect(plannedTaskDependencyIds(goal, tasks)).toEqual(['a', 'close_a']);
    expect(goal.assignment.routeId).toBe('a_route');
  });

  it('preserves old plan contracts without route metadata', () => {
    const input = node('input'),
      goal = node('goal', 'goal', ['input']);
    const version = taskVersion(goal.task);
    const parsed = parseCooperationPlan(problem, { tasks: [input.task, goal.task] });
    expect(parsed).toEqual({
      tasks: [input.task, goal.task],
      groups: [{ id: 'main', objective: 'Prove the original problem', status: 'active', revision: 0 }],
    });
    expect(plannedTaskDependencyIds(goal, [input, goal])).toEqual(['input']);
    expect(taskVersion(goal.task)).toBe(version);
    expect(goal.task.conditional).toBeUndefined();
    expect(goal.status).toBe('pending');
    checked(input);
  });

  it('passes route contracts through the plan parser without rewriting frozen goal dependencies', () => {
    const { tasks, routes, goal } = fixture();
    const version = taskVersion(goal.task);
    const parsed = parseCooperationPlan(problem, { tasks: tasks.map(item => item.task), proofRoutes: routes });
    expect(parsed.proofRoutes).toEqual(routes);
    expect(parsed.tasks.find(task => task.id === 'goal')!.dependsOn).toEqual([]);
    expect(taskVersion(parsed.tasks.find(task => task.id === 'goal')!)).toBe(version);
  });

  it('selects a checked B branch when the A branch is blocked or parked', () => {
    const { a, b, c, closeA, closeB, goal, tasks } = fixture();
    a.status = 'blocked';
    closeA.routeParking = ['a-obstruction'];
    checked(b);
    checked(c);
    checked(closeB, [b, c]);
    expect(plannedTaskDependencyIds(goal, tasks)).toEqual(['b', 'c', 'close_b']);
  });

  it('keeps original ordinary dependencies as additional AND conditions', () => {
    const { a, b, c, closeB, goal, tasks } = fixture(),
      extra = node('extra');
    goal.task = { ...goal.task, dependsOn: ['extra'] };
    a.status = 'blocked';
    checked(b);
    checked(c);
    checked(closeB, [b, c]);
    expect(plannedTaskDependencyIds(goal, [...tasks, extra])).toEqual(['extra', 'b', 'c', 'close_b']);
  });

  it('keeps an active A assignment fixed even when B becomes the only ready alternative', () => {
    const { a, b, c, closeA, closeB, goal, tasks } = fixture();
    checked(a);
    checked(closeA, [a]);
    checked(b);
    checked(c);
    checked(closeB, [b, c]);
    goal.assignment = {
      taskId: 'goal',
      taskDigest: taskVersion(goal.task),
      workerId: 'engineer',
      seedCommit: 'active-a-draft',
      routeId: 'a_route',
    };
    a.status = 'blocked';
    goal.status = 'running';
    expect(plannedTaskDependencyIds(goal, tasks)).toEqual(['a', 'close_a']);
    goal.parkedRoutes = { a_route: ['a-local-obstruction'] };
    expect(plannedTaskDependencyIds(goal, tasks)).toEqual(['a', 'close_a']);
  });

  it('never promotes checked closing helpers into original proof acceptance', () => {
    const { b, c, closeB, goal, tasks, routes } = fixture();
    checked(b);
    checked(c);
    checked(closeB, [b, c]);
    expect(describeProofRoutes(routes, tasks).routes[1].connection).toBe('awaiting-original-check');
    checked(goal, [closeB]);
    expect(describeProofRoutes(routes, tasks).routes[1].connection).toBe('closed-by-original-check');
  });
});
