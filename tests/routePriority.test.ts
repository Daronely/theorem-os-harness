import { describe, expect, it } from 'vitest';
import { proofRouteReady, type ProofRoute } from '../src/solver/proofRoutes';
import { createProofRoutePriority } from '../src/solver/routePriority';
import { taskVersion, type TaskRecord } from '../src/solver/tasks';
import { integratedProof } from './helpers/taskProof';

const node = (id: string, dependsOn: string[] = [], kind: 'lemma' | 'goal' = 'lemma'): TaskRecord => ({
  task: {
    id,
    kind,
    objective: id,
    dependsOn,
    revision: 0,
    proofPath: 'Submission.lean',
    theoremName: `Submission.${id}`,
    ...(kind === 'lemma' ? { type: 'True' } : {}),
  },
  status: 'pending',
  attempts: 0,
});
function checked(item: TaskRecord, uses: TaskRecord[] = []) {
  return integratedProof(item, { uses });
}
function conditional(item: TaskRecord, inputs: TaskRecord[]) {
  const proof = checked(item);
  delete item.integratedCheck;
  item.status = 'conditional';
  item.proof = proof;
  delete proof.references;
  proof.conditions = inputs.map(input => ({ taskId: input.task.id, taskDigest: taskVersion(input.task) }));
  return proof;
}
function fixture() {
  const a = node('a'),
    closeA = node('close_a', ['a']),
    b = node('b'),
    c = node('c');
  const closeB = node('close_b', ['b', 'c']),
    goal = node('goal', [], 'goal');
  const routes: ProofRoute[] = [
    { id: 'route_a', targetTaskId: 'goal', prerequisiteTaskIds: ['a'], closingTaskId: 'close_a' },
    { id: 'route_b', targetTaskId: 'goal', prerequisiteTaskIds: ['b', 'c'], closingTaskId: 'close_b' },
  ];
  goal.alternativeRoutes = routes;
  return { a, b, c, closeA, closeB, goal, routes, tasks: [a, closeA, b, c, closeB, goal] };
}

describe('evidence-based alternative route priority', () => {
  it('ranks a later route using its checked progress', () => {
    const { a, b, c, routes, tasks } = fixture();
    checked(b);
    const priority = createProofRoutePriority(tasks);
    expect(routes.toSorted(priority.compareRoutes).map(route => route.id)).toEqual(['route_b', 'route_a']);
    expect(priority.routes[1].checkedInputIds).toEqual(['b']);
    expect(priority.routes[1].frontierTaskIds).toEqual(['c']);
  });

  it('keeps a restored conditional receipt out of route readiness', () => {
    const { b, c, closeB, tasks } = fixture();
    conditional(closeB, [b, c]);
    const restored = JSON.parse(JSON.stringify(tasks)) as TaskRecord[];
    expect(createProofRoutePriority(restored).routes[1].closingEvidence).toBe('none');
  });

  it('reads unconditional evidence for ordering and readiness after restore', () => {
    const { b, c, closeB, routes, tasks } = fixture();
    checked(b);
    checked(c);
    checked(closeB, [b, c]);
    const restored = JSON.parse(JSON.stringify(tasks)) as TaskRecord[],
      priority = createProofRoutePriority(restored);
    expect(priority.routes[1].closingEvidence).toBe('checked');
    expect(priority.compareRoutes(routes[1], routes[0])).toBeLessThan(0);
    expect(proofRouteReady(routes[1], restored)).toBe(true);
  });

  it('drops checked priority after exact prerequisite versions change', () => {
    const { b, routes, tasks } = fixture();
    checked(b);
    expect(createProofRoutePriority(tasks).compareRoutes(routes[1], routes[0])).toBeLessThan(0);
    b.task = { ...b.task, type: 'False', revision: 1 };
    const priority = createProofRoutePriority(tasks);
    expect(priority.routes[1].checkedInputIds).toEqual([]);
    expect(priority.compareRoutes(routes[1], routes[0])).toBe(0);
  });

  it('does not reward a checked prerequisite with stale recorded transitive references', () => {
    const { b, tasks } = fixture(),
      input = node('input');
    checked(input);
    checked(b, [input]);
    input.task = { ...input.task, revision: 1 };
    expect(createProofRoutePriority([...tasks, input]).routes[1].checkedInputIds).toEqual([]);
  });

  it('recomputes positive evidence for the requested environment', () => {
    const { b, tasks } = fixture();
    checked(b);
    expect(createProofRoutePriority(tasks, { environmentDigest: 'environment' }).routes[1].checkedInputIds).toEqual([
      'b',
    ]);
    expect(createProofRoutePriority(tasks, { environmentDigest: 'changed' }).routes[1].checkedInputIds).toEqual([]);
  });

  it('does not assume an explicit environment for a conditional projection without references', () => {
    const { b, c, closeB, tasks } = fixture();
    conditional(closeB, [b, c]);
    expect(createProofRoutePriority(tasks, { environmentDigest: 'environment' }).routes[1].closingEvidence).toBe(
      'none',
    );
  });

  it('distinguishes a fully checked closing receipt from conditional evidence', () => {
    const { a, b, c, closeA, closeB, routes, tasks } = fixture();
    checked(a);
    checked(closeA, [a]);
    conditional(closeB, [b, c]);
    const priority = createProofRoutePriority(tasks);
    expect(priority.routes[0].closingEvidence).toBe('checked');
    expect(priority.compareRoutes(routes[0], routes[1])).toBeLessThan(0);
    expect(proofRouteReady(routes[0], tasks)).toBe(true);
  });

  it('uses structured obstruction state while preserving independent work on that route', () => {
    const { a, b, c, closeB, goal, routes, tasks } = fixture(),
      independent = node('independent');
    closeB.task = { ...closeB.task, dependsOn: ['b', 'c', independent.task.id] };
    const revised = { ...routes[1], prerequisiteTaskIds: ['b', 'c', independent.task.id] };
    goal.alternativeRoutes = [routes[0], revised];
    tasks.push(independent);
    checked(b);
    c.status = 'blocked';
    let priority = createProofRoutePriority(tasks);
    expect(priority.compareRoutes(routes[0], revised)).toBeLessThan(0);
    expect(priority.routes[1].blockedInputIds).toEqual(['c']);
    expect(independent.status).toBe('pending');
    c.status = 'pending';
    priority = createProofRoutePriority(tasks);
    expect(priority.compareRoutes(revised, routes[0])).toBeLessThan(0);
  });

  it('does not follow obsolete planned obstacles through a checked formal interface', () => {
    const { b, tasks } = fixture(),
      obsolete = node('obsolete');
    obsolete.status = 'blocked';
    b.task = { ...b.task, dependsOn: [obsolete.task.id] };
    checked(b);
    const priority = createProofRoutePriority([...tasks, obsolete]);
    expect(priority.routes[1].checkedInputIds).toEqual(['b']);
    expect(priority.routes[1].blockedInputIds).toEqual([]);
    expect(priority.routes[1].frontierTaskIds).not.toContain('obsolete');
  });

  it('keeps prose feedback from inventing an obstruction or a mathematical equivalence', () => {
    const { a, routes, tasks } = fixture();
    a.feedback = 'This route is impossible and duplicates route_b.';
    a.finding = 'A useful investigation still has unfinished steps.';
    const priority = createProofRoutePriority(tasks);
    expect(priority.routes[0].blockedInputIds).toEqual([]);
    expect(priority.compareRoutes(routes[0], routes[1])).toBe(0);
  });

  it('removes parking preference when an existing blocker is reopened', () => {
    const { b, goal, routes, tasks } = fixture();
    checked(b);
    goal.parkedRoutes = { route_b: ['concrete-blocker'] };
    expect(createProofRoutePriority(tasks).compareRoutes(routes[0], routes[1])).toBeLessThan(0);
    goal.parkedRoutes = {};
    expect(createProofRoutePriority(tasks).compareRoutes(routes[1], routes[0])).toBeLessThan(0);
  });

  it('diversifies equally evidenced routes when one is already running', () => {
    const { a, c, routes, tasks } = fixture();
    a.status = 'running';
    const priority = createProofRoutePriority(tasks);
    expect(priority.routes[0].runningInputIds).toEqual(['a']);
    expect(priority.compareRoutes(routes[1], routes[0])).toBeLessThan(0);
  });

  it('keeps checked progress ahead of diversity at the same obstruction level', () => {
    const { a, b, c, routes, tasks } = fixture();
    checked(b);
    c.status = 'running';
    const priority = createProofRoutePriority(tasks);
    expect(priority.compareRoutes(routes[1], routes[0])).toBeLessThan(0);
  });

  it('records a running helper shared by alternatives', () => {
    const { a, b, c, closeA, closeB, goal, tasks } = fixture(),
      shared = node('shared');
    a.task = { ...a.task, dependsOn: ['shared'] };
    b.task = { ...b.task, dependsOn: ['shared'] };
    shared.status = 'running';
    a.status = 'blocked';
    const priority = createProofRoutePriority([...tasks, shared]);
    expect(priority.routes[0].runningInputIds).toEqual(['shared']);
    expect(priority.routes[1].runningInputIds).toEqual(['shared']);
    expect(goal.alternativeRoutes).toHaveLength(2);
    expect(closeB.task.dependsOn).toEqual(['b', 'c']);
  });

  it('does not count a shared running input as spare capacity on either alternative', () => {
    const { a, b, routes, tasks } = fixture(),
      shared = node('shared');
    a.task = { ...a.task, dependsOn: ['shared'] };
    b.task = { ...b.task, dependsOn: ['shared'] };
    shared.status = 'running';
    const priority = createProofRoutePriority([...tasks, shared]);
    expect(priority.routes.map(route => route.runningInputIds)).toEqual([['shared'], ['shared']]);
    expect(priority.compareRoutes(routes[0], routes[1])).toBe(0);
  });

  it('records missing inputs without dropping a route or any remaining work', () => {
    const { b, c, routes, tasks } = fixture();
    const priority = createProofRoutePriority(tasks.filter(item => item !== c));
    expect(priority.routes).toHaveLength(2);
    expect(priority.routes[1].missingInputIds).toEqual(['c']);
    expect(priority.compareRoutes(routes[0], routes[1])).toBeLessThan(0);
    expect(b.status).toBe('pending');
  });

  it('preserves stable ties and does not use premise count as an estimate of difficulty', () => {
    const { routes, tasks } = fixture();
    const priority = createProofRoutePriority(tasks);
    expect(priority.compareRoutes(routes[0], routes[1])).toBe(0);
    expect(routes.toSorted(priority.compareRoutes)).toEqual(routes);
    expect([...routes].reverse().toSorted(priority.compareRoutes)).toEqual([...routes].reverse());
    expect(priority.compareRoutes(structuredClone(routes[0]), structuredClone(routes[1]))).toBe(0);
  });

  it('does not change assignments, owners, task versions, work sets, or acceptance', () => {
    const { a, b, goal, routes, tasks } = fixture();
    checked(b);
    a.task = { ...a.task, ownerId: 'researcher' };
    goal.status = 'running';
    goal.assignment = {
      taskId: goal.task.id,
      taskDigest: taskVersion(goal.task),
      workerId: 'engineer',
      seedCommit: 'saved-draft',
      routeId: routes[0].id,
    };
    const before = structuredClone(tasks),
      versions = tasks.map(item => taskVersion(item.task));
    createProofRoutePriority(tasks);
    expect(tasks).toEqual(before);
    expect(tasks.map(item => taskVersion(item.task))).toEqual(versions);
    expect(goal.assignment.routeId).toBe('route_a');
    expect(proofRouteReady(routes[1], tasks)).toBe(false);
  });

  it('keeps plans without alternatives in their existing order', () => {
    const tasks = [node('first'), node('second')],
      priority = createProofRoutePriority(tasks);
    expect(priority.routes).toEqual([]);
  });
});
