import { describe, expect, it } from 'vitest';
import { type SolverProblem } from '../src/solver/problem';
import { familyRanges, familyType, MAX_FAMILY_MEMBERS } from '../src/solver/taskFamilies';
import { parseCooperationPlan, taskVersion } from '../src/solver/tasks';

const problem = {
  ownedFiles: ['Submission.lean'],
  targets: [{ proofPath: 'Submission.lean', theoremName: 'Submission.main' }],
  declarations: { 'Submission.lean': [{ name: 'main', header: 'main : True' }] },
} as unknown as SolverProblem;
const family = { lo: 2, hi: 9, chunk: 3, predicate: 'Submission.Good' };
const familyTask = (extra: Record<string, unknown> = {}) => ({
  id: 'cases',
  kind: 'lemma',
  objective: 'Check the residue table.',
  theoremName: 'Submission.cases',
  proofPath: 'Submission.lean',
  dependsOn: ['base'],
  family,
  ownerId: 'prover',
  informalProof: 'Each residue by computation.',
  citations: ['Table 1'],
  ...extra,
});
const tasks = (extra: Record<string, unknown> = {}, more: Record<string, unknown>[] = []) => [
  {
    id: 'base',
    kind: 'lemma',
    objective: 'Prove the base.',
    theoremName: 'Submission.base',
    proofPath: 'Submission.lean',
    type: 'True',
  },
  familyTask(extra),
  {
    id: 'goal',
    kind: 'goal',
    objective: 'Prove the frozen target.',
    theoremName: 'Submission.main',
    dependsOn: ['cases'],
  },
  ...more,
];
const byId = (plan: { tasks: CooperativeTask[] }) => new Map(plan.tasks.map(task => [task.id, task]));
const caught = (run: () => unknown) => {
  try {
    run();
  } catch (error) {
    return String(error);
  }
  return 'no error';
};

describe('family lemma tasks', () => {
  it('derives the family type and one member task per chunk', () => {
    const plan = parseCooperationPlan(problem, { tasks: tasks() });
    expect(plan.tasks.map(task => task.id)).toEqual(['base', 'cases', 'cases_c0', 'cases_c1', 'cases_c2', 'goal']);
    const parsed = byId(plan);
    expect(parsed.get('cases')).toMatchObject({
      type: '∀ i : Nat, 2 ≤ i → i < 9 → Submission.Good i',
      conditional: true,
      dependsOn: ['base', 'cases_c0', 'cases_c1', 'cases_c2'],
      family,
      ownerId: 'prover',
    });
    expect(familyRanges(family)).toEqual([
      { lo: 2, hi: 5 },
      { lo: 5, hi: 8 },
      { lo: 8, hi: 9 },
    ]);
    familyRanges(family).forEach((range, index) => {
      const member = parsed.get(`cases_c${index}`)!;
      expect(member).toEqual({
        id: `cases_c${index}`,
        kind: 'lemma',
        revision: 0,
        proofPath: 'Submission.lean',
        theoremName: `Submission.cases_c${index}`,
        type: familyType(range.lo, range.hi, 'Submission.Good'),
        dependsOn: ['base'],
        familyMember: 'cases',
        objective: expect.stringContaining(`prove Submission.Good i for ${range.lo} ≤ i < ${range.hi}`),
      });
    });
    // With no other inputs, the members are still the family's inputs.
    expect(
      byId(parseCooperationPlan(problem, { tasks: tasks({ dependsOn: undefined }) })).get('cases')!.dependsOn,
    ).toEqual(['cases_c0', 'cases_c1', 'cases_c2']);
    expect(caught(() => parseCooperationPlan(problem, { tasks: tasks({ dependsOn: 'base' }) }))).toContain(
      '"field":"dependsOn"',
    );
  });

  it('passes route control to members, keeps an explicit unconditional family and rejects a member theorem name clash', () => {
    const groups = [
      { id: 'main', objective: 'Prove the original problem' },
      { id: 'table', objective: 'Residue table' },
    ];
    const parsed = byId(
      parseCooperationPlan(problem, {
        tasks: tasks({ status: 'paused', groupId: 'table', sharing: 'problem', conditional: false }).map(task =>
          task.id === 'base' ? { ...task, sharing: 'problem' } : task,
        ),
        groups,
      }),
    );
    expect(parsed.get('cases')).toMatchObject({ conditional: false, status: 'paused', groupId: 'table' });
    for (const id of ['cases_c0', 'cases_c1', 'cases_c2'])
      expect(parsed.get(id)).toMatchObject({ status: 'paused', groupId: 'table', sharing: 'problem' });
    expect(
      caught(() =>
        parseCooperationPlan(problem, {
          tasks: tasks({}, [
            { id: 'clash', kind: 'lemma', objective: 'Clash.', theoremName: 'Other.cases_c1', type: 'True' },
          ]),
        }),
      ),
    ).toContain('math_plan_duplicate_task');
  });

  it('rederives members from a reparsed accepted graph without changing any task version', () => {
    const first = parseCooperationPlan(problem, { tasks: tasks() });
    const again = parseCooperationPlan(problem, JSON.parse(JSON.stringify(first)));
    expect(again.tasks).toEqual(first.tasks);
    expect(again.tasks.map(taskVersion)).toEqual(first.tasks.map(taskVersion));
  });

  it('keeps unchanged member contracts when the range grows and drops stale members when it shrinks', () => {
    const first = byId(parseCooperationPlan(problem, { tasks: tasks() }));
    const accepted = [...first.values()];
    const resize = (hi: number) =>
      byId(
        parseCooperationPlan(problem, {
          tasks: accepted.map(task => (task.id === 'cases' ? { ...task, family: { ...family, hi } } : task)),
        }),
      );
    const grown = resize(12);
    expect(taskVersion(grown.get('cases_c0')!)).toBe(taskVersion(first.get('cases_c0')!));
    expect(taskVersion(grown.get('cases_c1')!)).toBe(taskVersion(first.get('cases_c1')!));
    expect(grown.get('cases_c2')!.type).toBe(familyType(8, 11, 'Submission.Good'));
    expect(grown.get('cases_c3')!.type).toBe(familyType(11, 12, 'Submission.Good'));
    expect(grown.get('cases')!.dependsOn).toEqual(['base', 'cases_c0', 'cases_c1', 'cases_c2', 'cases_c3']);
    const shrunk = resize(6);
    expect([...shrunk.keys()]).toEqual(['base', 'cases', 'cases_c0', 'cases_c1', 'goal']);
    expect(shrunk.get('cases')!).toMatchObject({
      type: familyType(2, 6, 'Submission.Good'),
      dependsOn: ['base', 'cases_c0', 'cases_c1'],
    });
    expect(shrunk.get('cases_c1')!.type).toBe(familyType(5, 6, 'Submission.Good'));
  });

  it('rejects a Lead task written under a derived member id but drops a marked stale member', () => {
    const accepted = parseCooperationPlan(problem, { tasks: tasks() }).tasks;
    const edited = accepted.map(task =>
      task.id === 'cases_c1' ? { ...task, familyMember: undefined, objective: 'My own member.' } : task,
    );
    expect(caught(() => parseCooperationPlan(problem, { tasks: edited }))).toContain('math_plan_family_member_edited');
    expect(
      caught(() =>
        parseCooperationPlan(problem, {
          tasks: tasks({}, [
            { id: 'cases_c0', kind: 'lemma', objective: 'Mine.', theoremName: 'Submission.mine', type: 'True' },
          ]),
        }),
      ),
    ).toContain('"familyId":"cases"');
    // Every id under the family's member prefix is reserved, even past the derived range.
    expect(
      caught(() =>
        parseCooperationPlan(problem, {
          tasks: tasks({}, [
            { id: 'cases_c3', kind: 'lemma', objective: 'Extra.', theoremName: 'Submission.extra', type: 'True' },
          ]),
        }),
      ),
    ).toContain('math_plan_family_member_edited');
    expect(
      byId(
        parseCooperationPlan(problem, {
          tasks: tasks({}, [
            { id: 'cases_cx', kind: 'lemma', objective: 'Extra.', theoremName: 'Submission.extra', type: 'True' },
          ]),
        }),
      ).get('cases_cx')!.familyMember,
    ).toBeUndefined();
    const orphan = { ...accepted.find(task => task.id === 'cases_c2')!, familyMember: 'gone' };
    expect(parseCooperationPlan(problem, { tasks: [...tasks(), orphan] }).tasks.map(task => task.id)).toEqual([
      'base',
      'cases',
      'cases_c0',
      'cases_c1',
      'cases_c2',
      'goal',
    ]);
  });

  it.each([
    [{ family: [] }, 'family'],
    [{ family: { ...family, extra: 1 } }, 'family'],
    [{ family: { ...family, lo: 9 } }, 'family.range'],
    [{ family: { ...family, lo: -1 } }, 'family.range'],
    [{ family: { ...family, hi: 2.5 } }, 'family.range'],
    [{ family: { ...family, chunk: 0 } }, 'family.chunk'],
    [{ family: { ...family, lo: 0, hi: MAX_FAMILY_MEMBERS + 1, chunk: 1 } }, 'family.chunk'],
    [{ family: { ...family, predicate: 'i.succ_pos' } }, 'family.predicate'],
    [{ family: { ...family, predicate: 'Good i' } }, 'family.predicate'],
    [{ family: { ...family, predicate: 3 } }, 'family.predicate'],
    [{ kind: 'research' }, 'kind'],
    [{ declaration: 'definition' }, 'kind'],
    [{ id: 'c'.repeat(60) }, 'id'],
  ])('names the invalid field of %j', (extra, field) => {
    expect(caught(() => parseCooperationPlan(problem, { tasks: tasks(extra) }))).toContain(`"field":"${field}"`);
  });

  it('accepts the largest family and the longest family id', () => {
    const largest = parseCooperationPlan(problem, {
      tasks: tasks({ id: 'c'.repeat(59), family: { ...family, lo: 0, hi: MAX_FAMILY_MEMBERS, chunk: 1 } }).map(task =>
        task.id === 'goal' ? { ...task, dependsOn: ['c'.repeat(59)] } : task,
      ),
    });
    expect(largest.tasks).toHaveLength(3 + MAX_FAMILY_MEMBERS);
    expect(largest.tasks.at(-2)!.id).toBe(`${'c'.repeat(59)}_c${MAX_FAMILY_MEMBERS - 1}`);
  });
});
