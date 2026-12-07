import { describe, expect, it } from 'vitest';
import { RouteBlockerValidationError, validateBlockerProposals } from '../src/solver/routeControl';
import type { TaskRecord } from '../src/solver/tasks';

const proposal = {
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

  it('permits reopen evidence only from the declared dependency cone', () => {
    const root = node('root'),
      intermediate = node('intermediate', ['root']),
      target = node('target', ['intermediate']);
    const unrelated = node('unrelated'),
      tasks = [root, intermediate, target, unrelated];
    expect(() =>
      validateBlockerProposals(
        [{ ...proposal, reopenOn: [{ kind: 'dependency-checked', taskId: 'root' }] }],
        target.task,
        tasks,
      ),
    ).not.toThrow();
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
    expect(() =>
      validateBlockerProposals(
        [{ ...proposal, reopenOn: [{ kind: 'dependency-checked', taskId: '__proto__' }] }],
        target.task,
        tasks,
      ),
    ).not.toThrow();
  });
});
