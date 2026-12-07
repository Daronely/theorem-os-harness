import { describe, expect, it } from 'vitest';
import {
  isFinalCandidateReview,
  parseCooperationPlan,
  type CooperativeTask,
  type TaskRecord,
} from '../src/solver/tasks';
import type { SolverProblem } from '../src/solver/problem';

const node = (id: string, kind: CooperativeTask['kind']): TaskRecord => ({
  task: {
    id,
    kind,
    objective: id,
    revision: 0,
    dependsOn: [],
    ...(kind === 'goal' ? { proofPath: 'Submission.lean', theoremName: `Submission.${id}` } : {}),
  },
  status: 'pending',
  attempts: 0,
});
describe('candidate review is reserved for the fixed Reviewer', () => {
  it.each(['research', 'sketch', 'legacy'] as const)('recognizes a %s candidate review', kind => {
    const review = node(
      kind === 'legacy' ? 'independent_candidate_review' : 'review',
      kind === 'sketch' ? 'sketch' : 'research',
    );
    review.task = { ...review.task, reviewScope: kind === 'legacy' ? 'feasibility' : 'final-candidate' };
    expect(isFinalCandidateReview(review.task)).toBe(true);
  });

  it('keeps mathematical feasibility research available before its proof dependencies', () => {
    const research = node('route_audit', 'research');
    research.task = { ...research.task, reviewScope: 'feasibility', dependsOn: ['goal'] };
    expect(isFinalCandidateReview(research.task)).toBe(false);
  });

  it('preserves and validates explicit review scope without relaxing original goal coverage', () => {
    const goal = node('goal', 'goal'),
      review = node('route_audit', 'research');
    const problem = {
      ownedFiles: ['Submission.lean'],
      targets: [{ proofPath: 'Submission.lean', theoremName: 'Submission.goal' }],
      declarations: { 'Submission.lean': [] },
    } as unknown as SolverProblem;
    const plan = { tasks: [goal.task, { ...review.task, reviewScope: 'feasibility' }] };
    expect(parseCooperationPlan(problem, plan).tasks[1].reviewScope).toBe('feasibility');
    expect(() =>
      parseCooperationPlan(problem, { tasks: [{ ...goal.task, reviewScope: 'final-candidate' }, review.task] }),
    ).toThrow('math_plan_invalid_task');
    expect(() =>
      parseCooperationPlan(problem, { tasks: [goal.task, { ...review.task, reviewScope: 'unknown' }] }),
    ).toThrow('math_plan_invalid_task');
  });
});
