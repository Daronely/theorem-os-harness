import fs from 'node:fs';
import path from 'node:path';
import { afterEach, describe, expect, it } from 'vitest';
import { readMathAgentSkill } from '../src/runtime/agentSkills';
import { prepareResearchSkill, researchSkillIdentity } from '../src/solver/researchSkill';
import { buildResearchContext, finalizeResearchDispatch } from '../src/solver/modules/context';
import { buildRunInspection, renderRunInspection } from '../src/solver/inspection';
import { parseCooperationPlan } from '../src/solver/tasks';
import { leadWorker, localExample, peerWorker, solverState } from './helpers/solver';

const roots: string[] = [];
afterEach(() => {
  for (const root of roots.splice(0)) fs.rmSync(root, { recursive: true, force: true });
});

function fixture(parallel = true) {
  const base = localExample('full-skill-workflow-');
  roots.push(base.directory);
  const workers = [
    leadWorker(base.problem, base.workspace),
    ...(parallel ? [peerWorker(base, 'engineer', { role: 'engineer' })] : []),
  ];
  const identity = researchSkillIdentity(readMathAgentSkill(path.resolve('skills/theoremos-research/SKILL.md')));
  const skill = prepareResearchSkill(path.resolve('.'), base.workspace, identity, base.problem);
  const plan = parseCooperationPlan(base.problem, {
    tasks: [
      ...base.problem.targets.map((target, index) => ({
        id: 'goal' + index,
        kind: 'goal',
        objective: 'Prove the frozen target.',
        ...target,
      })),
      {
        id: 'helper',
        kind: 'lemma',
        objective: 'Establish the helper for its exact consumer.',
        type: '∀ n : Nat, n = n',
        proofPath: 'Submission.lean',
        theoremName: 'Tutorial.helper',
        dependsOn: [],
      },
    ],
  });
  const state = solverState(base.problem, base.workspace, {
    runId: 'full-skill',
    phase: 'prepared',
    researchMode: 'skill',
    researchSkillWorkflow: 'full',
    researchSkill: identity,
    workerCount: workers.length,
    coordination: parallel ? 'cooperative' : 'independent',
    ...(parallel
      ? {
          workers: workers.map(worker => ({ ...worker, phase: 'prepared', turns: 0 })),
          cooperation: {
            tasks: plan.tasks.map(task => ({ task, status: 'pending', attempts: 0 })),
            groups: plan.groups.map(group => ({ group, turns: 0 })),
          },
        }
      : {}),
  });
  const access = {
    root: path.resolve('.'),
    worktree: base.workspace,
    environment: {},
    taskText: 'Prove the frozen original targets.',
    retrievalRoot: base.workspace,
    researchSkill: skill,
  };
  return { ...base, state, workers, access, skill };
}

describe('Skill methods with complete host workflows', () => {
  it('retains standalone declaration delivery and same-thread continuation with full source context available', () => {
    const f = fixture(false);
    const context = buildResearchContext(f.problem, f.state, f.access);
    expect(context.message).toContain(f.problem.targets[0]!.theoremName);
    const help = fs.readFileSync(path.join(f.workspace, '.scratch/theoremos-help.md'), 'utf8');
    expect(help).toContain('.scratch/declaration-submission.json');
    const next = finalizeResearchDispatch(context, { continuation: true });
    expect(next.manifest?.included).toContainEqual(
      expect.objectContaining({ id: 'same-thread-skill-research', required: true }),
    );
    expect(next.message).not.toContain(f.access.taskText);
    expect(next.manifest!.usedBytes).toBeLessThan(context.manifest!.usedBytes);
  });

  it('reports multiagent Skill plans and evidence rather than rendering the run as a single researcher', () => {
    const f = fixture();
    f.state.cooperation!.planVersion = 'frozen-plan';
    const report = buildRunInspection(f.state);
    expect(report.configuration.researchSkillWorkflow).toBe('full');
    expect(report.workers.map(worker => worker.role)).toEqual(['lead', 'engineer']);
    const text = renderRunInspection(report);
    expect(text).toContain('Plan version: frozen-plan');
    expect(text).toContain('helper');
  });
});
