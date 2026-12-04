// Verify the standalone plan commands against the archived graph contract and authenticated workspace.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { bootstrapLeanTask } from '../src/math/leanTask';
import { bootstrapLocalExample } from '../src/math/localExample';
import { readSolverProblem } from '../src/solver/problem';
import { validateCooperationPlan, type PlanToolContext } from '../src/solver/planTool';
import { parseLeadPlan } from '../src/solver/cooperationShared';
const binaries = ['target/release/theorem-os', 'target/release/theorem-os-agent'].map(file => path.resolve(file));
const root = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'native-plan-')));
const invoke = (binary: string, args: string[], input: string | Buffer) => {
  const child = spawnSync(binary, ['plan-validate', ...args], { input, encoding: 'utf8', timeout: 15000 });
  assert.equal(child.stderr, '');
  const result = JSON.parse(child.stdout);
  assert.equal(child.status, result.ok === false ? 1 : 0);
  return result;
};
let checks = 0;
try {
  const workspace = path.join(root, 'tutorial');
  const receipt = bootstrapLocalExample(workspace);
  const problem = readSolverProblem(workspace, receipt.activeProblemPath);
  const goals = problem.targets.map((t, i) => ({
    id: 'goal' + i,
    kind: 'goal',
    objective: 'Prove the goal.',
    theoremName: t.theoremName,
  }));
  const helper = { id: 'step', kind: 'lemma', objective: 'Prove the helper.', type: 'True', theoremName: 'step' };
  const full = { tasks: [helper, ...goals.map(t => ({ ...t, dependsOn: ['step'] }))] };
  const base = { ...parseLeadPlan(problem, full), version: 'v1' };
  const compare = (where: string, candidate: unknown, context: PlanToolContext) => {
    const expected = JSON.parse(JSON.stringify(validateCooperationPlan(candidate, context)));
    for (const binary of binaries) {
      assert.deepEqual(
        invoke(binary, ['--worktree', where, '--file', '-'], JSON.stringify(candidate)),
        expected,
        JSON.stringify(candidate),
      );
      checks++;
    }
  };
  compare(workspace, full, { problem });
  const candidateFile = path.join(root, 'candidate.json');
  fs.writeFileSync(candidateFile, '\uFEFF' + JSON.stringify(full));
  assert.deepEqual(
    invoke(binaries[0]!, ['--file', candidateFile, '--workspace', workspace], ''),
    JSON.parse(JSON.stringify(validateCooperationPlan(full, { problem }))),
  );
  const archive = path.join(root, 'archive');
  fs.mkdirSync(archive);
  fs.writeFileSync(path.join(archive, 'COOPERATION.json'), JSON.stringify({ planTool: { problem, base } }));
  const cases: unknown[] = [
    null,
    {},
    full,
    { tasks: [] },
    { tasks: goals },
    { tasks: [...goals, goals[0]] },
    { tasks: [...goals, { ...helper, conditional: 1 }] },
    { tasks: [{ ...goals[0], status: 'verified' }, goals[1]] },
    { tasks: [...goals, { ...helper, type: '/- hidden -/ private theorem x : True' }] },
    { tasks: [{ ...goals[0], dependsOn: ['step'] }, goals[1], { ...helper, dependsOn: ['goal0'] }] },
    { tasks: [{ ...goals[0], dependsOn: ['missing'] }, goals[1]] },
    { tasks: [...goals, { ...helper, family: { lo: 0, hi: 17, chunk: 5, predicate: 'Demo.P' } }] },
    { tasks: [...goals, { ...helper, family: { lo: 0, hi: 17, chunk: 0, predicate: 'Demo.P' } }] },
    { ...full, proofRoutes: [{ id: 'route', targetTaskId: 'goal0', prerequisiteTaskIds: [], closingTaskId: 'step' }] },
    {
      ...full,
      proofRoutes: [{ id: 'route', targetTaskId: 'goal0', prerequisiteTaskIds: ['step'], closingTaskId: 'step' }],
    },
    {
      tasks: goals.map((t, i) => ({ ...t, groupId: 'g' + i })),
      groups: [
        { id: 'g0', objective: 'zero' },
        { id: 'g1', objective: 'one' },
      ],
    },
    { baseVersion: 'v1', upsert: [{ id: 'step', ownerId: 'w' }] },
    { baseVersion: 'v1', remove: ['step'] },
    {
      baseVersion: 'v1',
      tasks: { upsert: [{ id: 'next', kind: 'sketch', objective: 'Check for alternatives.', status: 'pending' }] },
    },
    { baseVersion: 'stale', upsert: [] },
    { baseVersion: 'v1', upsert: [{ id: 'step' }, { id: 'step' }] },
    { ...full, retireRoutes: [{ routeId: 'r', reason: '  exhausted  ', evidenceRefs: [' source '] }] },
    { ...full, retireRoutes: [{ routeId: 'r', reason: '', evidenceRefs: [0] }] },
    {
      ...full,
      nextCheckDecisions: [{ checkId: 'a'.repeat(64), outcomeDeliveryId: 'd', action: 'revise', reason: '  revise  ' }],
    },
    { ...full, nextCheckDecisions: [{ checkId: 's' }] },
    { ...full, progressReview: { id: 'r', reason: '🦀'.repeat(1001), nextChecks: [] } },
    {
      ...full,
      progressReview: {
        id: 'r',
        reason: 'continue',
        nextChecks: [
          {
            targetTaskId: 'goal0',
            action: 'construction-check',
            objective: '  Check  ',
            expectedEvidence: '  Terms  ',
          },
        ],
      },
    },
    { baseVersion: 'v1', goalPath: { adopt: [] } },
    { ...full, goalPath: { decline: [] } },
  ];
  for (const item of cases) compare(archive, item, { problem, base });
  const insufficient = path.join(root, 'empty');
  fs.mkdirSync(insufficient);
  fs.writeFileSync(path.join(insufficient, 'COOPERATION.json'), '{}');
  assert.equal(
    invoke(binaries[0]!, ['--workspace', insufficient], JSON.stringify(full)).error,
    'math_plan_workspace_context_missing',
  );
  assert.equal(invoke(binaries[0]!, ['--workspace', insufficient], 'not JSON').error, 'math_plan_json_invalid');
  assert.equal(invoke(binaries[0]!, [], Buffer.alloc(1_000_001)).error, 'math_plan_cli_input_invalid');
  fs.linkSync(candidateFile, path.join(root, 'linked'));
  assert.equal(invoke(binaries[0]!, ['--file', candidateFile], '').error, 'math_plan_file_unreadable');
  fs.writeFileSync(path.join(receipt.projectRoot, 'Challenge.lean'), 'changed\n');
  assert.equal(invoke(binaries[0]!, ['--workspace', workspace], JSON.stringify(full)).ok, false);
  const prepared = bootstrapLeanTask(path.join(root, 'prepared'), {
    task: 'Prove the identity.',
    source: 'theorem reflexive_example (a : Nat) : a = a := by sorry\n',
  });
  const authenticated = readSolverProblem(prepared.workspaceRoot, prepared.activeProblemPath);
  const packet = {
    tasks: authenticated.targets.map(t => ({
      id: 'goal',
      kind: 'goal',
      objective: 'Prove the identity.',
      theoremName: t.theoremName,
    })),
  };
  compare(prepared.workspaceRoot, packet, { problem: authenticated });
  fs.writeFileSync(prepared.activeProblemPath, JSON.stringify({ ...prepared, publicObligations: [] }));
  for (const binary of binaries)
    assert.equal(invoke(binary, ['--workspace', prepared.workspaceRoot], JSON.stringify(packet)).ok, false);
  console.log(
    `${checks} complete plan outputs match across both native binaries. CLI limits, archive selection and forged receipts also checked.`,
  );
} finally {
  fs.rmSync(root, { recursive: true, force: true });
}
