import { expect, it } from 'vitest';
import { hasTaskConnectionCheck } from '../src/solver/taskConnections';
import { taskVersion, type TaskAssignment, type TaskRecord } from '../src/solver/tasks';
import { archivedConnectionCheck } from './helpers/taskConnection';

const identity = { environmentDigest: 'environment', problemReceiptDigest: 'problem' };
const records = (): TaskRecord[] => [
  {
    task: {
      id: 'input',
      kind: 'lemma',
      objective: 'Core input',
      type: 'True',
      theoremName: 'N.input',
      proofPath: 'Submission.lean',
      revision: 0,
      dependsOn: [],
    },
    status: 'pending',
    attempts: 0,
  },
  {
    task: {
      id: 'consumer',
      kind: 'goal',
      objective: 'Apply the input',
      theoremName: 'N.target',
      proofPath: 'Submission.lean',
      revision: 0,
      dependsOn: ['input'],
    },
    status: 'pending',
    attempts: 8,
  },
];
const assignmentFor = (tasks: TaskRecord[]): TaskAssignment => ({
  taskId: tasks[1].task.id,
  taskDigest: taskVersion(tasks[1].task),
  workerId: 'engineer',
  seedCommit: 'fixed-seed',
  dependencies: [{ taskId: tasks[0].task.id, taskDigest: taskVersion(tasks[0].task) }],
});

it('accepts an archived connection check only for its original task and dispatch', () => {
  const tasks = records();
  const task = tasks[1].task;
  const assignment: TaskAssignment = { ...assignmentFor(tasks), assignmentId: 'dispatch-1' };
  assignment.connectionCheck = archivedConnectionCheck(assignment, identity);
  expect(hasTaskConnectionCheck(task, assignment)).toBe(true);
  expect(hasTaskConnectionCheck(task, { ...assignment, seedCommit: 'other' })).toBe(false);
  expect(hasTaskConnectionCheck(task, { ...assignment, workerId: 'another-worker' })).toBe(false);
  expect(hasTaskConnectionCheck(task, { ...assignment, assignmentId: 'dispatch-2' })).toBe(false);
  expect(hasTaskConnectionCheck({ ...task, objective: 'Changed contract' }, assignment)).toBe(false);
});
