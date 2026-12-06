import fs from 'node:fs';
import path from 'node:path';
import { afterEach, describe, expect, it } from 'vitest';
import { mathDigest } from '../src/math/mathRuntimeIo';
import { readMathAgentSkill } from '../src/runtime/codexSkills';
import { buildResearchContext, finalizeResearchDispatch, type ContextBundle } from '../src/solver/modules/context';
import { researchSkillIdentity } from '../src/solver/researchSkill';
import { buildSkillResearchContext, teamTurnTiming } from '../src/solver/skillResearchContext';
import { localExample, solverState } from './helpers/solver';

const roots: string[] = [];
afterEach(() => {
  for (const root of roots.splice(0)) fs.rmSync(root, { recursive: true, force: true });
});

function fixture() {
  const base = localExample('skill-context-continuation-');
  roots.push(base.directory);
  const projected = path.join(base.workspace, '.agents/skills/theoremos-research');
  fs.mkdirSync(path.join(base.workspace, '.scratch'), { recursive: true });
  fs.mkdirSync(path.dirname(projected), { recursive: true });
  fs.cpSync(path.resolve('skills/theoremos-research'), projected, { recursive: true });
  const skill = readMathAgentSkill(path.join(projected, 'SKILL.md'));
  const state = solverState(base.problem, base.workspace, {
    runId: 'skill-context',
    phase: 'prepared',
    researchMode: 'skill',
    researchSkill: researchSkillIdentity(skill),
  });
  const taskText = 'Frozen task contract: prove every original target with exactly its original assumptions.';
  const access = {
    root: path.resolve('.'),
    worktree: base.workspace,
    environment: {},
    taskText,
    retrievalRoot: base.workspace,
    researchSkill: skill,
  };
  const build = (feedback?: string, maxContextBytes?: number): ContextBundle => {
    const current = { ...access, sourceFeedback: feedback, maxContextBytes };
    return buildSkillResearchContext(base.problem, state, current);
  };
  return { ...base, state, taskText, access, build };
}

it('gives a solo proof writer editable paths and a check that both work from its starting directory', () => {
  const f = fixture();
  f.state.researchSkillWorkflow = 'full';
  const { instructions } = buildResearchContext(f.problem, f.state, f.access);
  for (const file of f.problem.ownedFiles) {
    const relative = path.join(f.problem.projectRelative, file);
    expect(instructions).toContain(JSON.stringify(relative));
    expect(fs.existsSync(path.join(f.workspace, relative))).toBe(true);
  }
  expect(instructions).toContain("check-lean --worktree . --file 'Submission.lean' --timeout-seconds 0 --brief");
  expect(instructions).toContain('.scratch/tmp/');
});

it.each([buildSkillResearchContext, buildResearchContext])(
  'avoids resending an identical informal statement while retaining a distinct task instruction',
  build => {
    const f = fixture();
    f.state.researchSkillWorkflow = 'full';
    const informal = f.problem.contract.informalStatement;
    const duplicate = finalizeResearchDispatch(build(f.problem, f.state, { ...f.access, taskText: informal }));
    expect(duplicate.message.split(informal)).toHaveLength(2);
    const distinct = finalizeResearchDispatch(build(f.problem, f.state, f.access));
    expect(distinct.message).toContain(informal);
    expect(distinct.message).toContain(f.taskText);
  },
);

it('shows standard-library tactic availability only for a solo solver with a standard Lean task receipt', () => {
  const f = fixture();
  f.state.researchSkillWorkflow = 'full';
  const instructions = (leanTaskEnvironment?: 'standard' | 'mathlib') =>
    buildResearchContext({ ...f.problem, kind: 'lean-task', leanTaskEnvironment }, f.state, f.access).instructions;
  expect(instructions('standard')).toContain('Mathlib tactics such as ring and nlinarith are unavailable.');
  for (const environment of ['mathlib', undefined] as const)
    expect(instructions(environment)).toContain(
      'Pinned Mathlib imports are allowed in Mathlib projects without cycles.',
    );
});

describe('team turn timing', () => {
  it.each([Infinity, 0])('sets the checkpoint from the run budget alone when the turn limit is %s', maxTurnMs => {
    expect(teamTurnTiming(maxTurnMs, 900_000)).toEqual({ turnCheckpointMs: 720_000 });
  });

  it('uses the shorter available run budget while preserving the configured turn timeout', () => {
    expect(teamTurnTiming(300_000, 100_003)).toEqual({ turnTimeoutMs: 300_000, turnCheckpointMs: 80_002 });
    expect(teamTurnTiming(300_000, 1)).toEqual({ turnTimeoutMs: 300_000, turnCheckpointMs: 1 });
  });

  it.each([Infinity, 0, -1, NaN])('ignores an unavailable remaining run budget of %s', remainingRunMs => {
    expect(teamTurnTiming(300_000, remainingRunMs)).toEqual(teamTurnTiming(300_000));
    expect(teamTurnTiming(Infinity, remainingRunMs)).toEqual({});
  });
});

describe('same-thread Skill context', () => {
  it('refreshes execution time on continuation and retains it as required context', () => {
    const f = fixture();
    f.state.researchSkillWorkflow = 'full';
    f.state.researchDelegation = { mode: 'team', maxAgents: 3 };
    f.state.agentTeam = {
      schema: 'theorem-os.agent-team.v1',
      transport: 'codex-shared',
      workers: [],
      events: [],
      deliveries: [],
      adoptions: [],
      operations: [],
    };
    let remainingRunMs = 1_200_000;
    const context = buildResearchContext(f.problem, f.state, {
      ...f.access,
      executionLimits: { ...teamTurnTiming(300_000), remainingRunMs: () => remainingRunMs },
    });
    const readLimits = (dispatch: ContextBundle) => {
      expect(dispatch.manifest!.included.find(item => item.id === 'execution-limits')).toMatchObject({
        required: true,
        kind: 'feedback',
      });
      expect(dispatch.manifest!.usedBytes).toBe(
        Buffer.byteLength(dispatch.instructions) + Buffer.byteLength(dispatch.message),
      );
      const limits = dispatch.message.split('Execution limits (milliseconds):\n')[1]!.split('\n')[0]!;
      return JSON.parse(limits);
    };
    expect(readLimits(finalizeResearchDispatch(context))).toEqual({
      remainingRunMs: 1_200_000,
      turnCheckpointMs: 240_000,
      turnTimeoutMs: 300_000,
    });
    remainingRunMs = 450_000;
    expect(readLimits(finalizeResearchDispatch(context, { continuation: true }))).toEqual({
      remainingRunMs: 450_000,
      turnCheckpointMs: 240_000,
      turnTimeoutMs: 300_000,
    });
    const unbounded = buildResearchContext(f.problem, f.state, {
      ...f.access,
      executionLimits: { ...teamTurnTiming(Infinity), remainingRunMs: () => Infinity },
    });
    for (const continuation of [false, true]) {
      const dispatch = finalizeResearchDispatch(unbounded, { continuation });
      expect(dispatch.manifest!.included.some(item => item.id === 'execution-limits')).toBe(false);
      expect(dispatch.message).not.toContain('Execution limits');
    }
    const turnOnly = buildResearchContext(f.problem, f.state, {
      ...f.access,
      executionLimits: { ...teamTurnTiming(300_000), remainingRunMs: () => Infinity },
    });
    expect(readLimits(finalizeResearchDispatch(turnOnly))).toEqual({
      turnCheckpointMs: 240_000,
      turnTimeoutMs: 300_000,
    });
  });

  it('sends the full frozen problem initially and current feedback without repeating it on continuation', () => {
    const f = fixture();
    fs.writeFileSync(
      path.join(f.workspace, '.scratch/declaration-feedback.json'),
      JSON.stringify({ status: 'rejected' }),
    );
    const context = f.build('Restore the frozen source scope before resubmitting.');
    const full = finalizeResearchDispatch(context);
    const continued = finalizeResearchDispatch(context, { continuation: true });
    expect(full.message).toContain(f.taskText);
    expect(full.message).toContain(f.problem.targets[0]!.theoremName);
    expect(continued.message).not.toContain(f.taskText);
    expect(continued.message).toContain(f.problem.receiptDigest);
    expect(continued.message).toContain(f.state.environmentDigest);
    expect(continued.message).toContain('Restore the frozen source scope before resubmitting.');
    expect(continued.message).toContain('declaration-feedback.json');
    expect(continued.message).toContain('RESEARCH.md');
    expect(continued.instructions).toBe(full.instructions);
    expect(continued.instructions).toMatch(
      /(?:Accepted proofs cannot use|Proofs must be free of) sorry, admit, native_decide, unsafe (?:or|and) new axioms/u,
    );
    expect(Buffer.byteLength(continued.message)).toBeLessThan(Buffer.byteLength(full.message));
    expect(continued.manifest?.included.some(item => item.id === 'original-problem')).toBe(false);
    expect(continued.manifest?.included.some(item => item.kind === 'feedback')).toBe(true);
    const evidenceRoot = process.env.THEOREMOS_SKILL_EFFICIENCY_EVIDENCE_DIR;
    if (evidenceRoot) {
      fs.mkdirSync(evidenceRoot, { recursive: true });
      fs.writeFileSync(
        path.join(evidenceRoot, 'standalone-context.json'),
        JSON.stringify(
          {
            schema: 'theoremos.skill-context-measurement.v1',
            fixture: 'disposable-local-example',
            actualModelCalls: 0,
            fullMessageBytes: Buffer.byteLength(full.message),
            continuationMessageBytes: Buffer.byteLength(continued.message),
            instructionsBytes: Buffer.byteLength(full.instructions),
            full,
            continued,
          },
          null,
          2,
        ),
      );
    }
  });

  it('accounts for the actual continuation and checkpoint under the existing context limit', () => {
    const f = fixture(),
      checkpointInstruction = 'Save the current exact unresolved inference before returning.';
    const context = f.build();
    const full = finalizeResearchDispatch(context);
    const continued = finalizeResearchDispatch(context, { continuation: true, checkpointInstruction });
    expect(continued.message).toContain(checkpointInstruction);
    expect(continued.manifest?.usedBytes).toBe(
      Buffer.byteLength(continued.instructions) + Buffer.byteLength(continued.message),
    );
    expect(continued.manifest?.contentDigest).toBe(
      mathDigest(
        JSON.stringify({
          instructions: continued.instructions,
          message: continued.message,
        }),
      ),
    );
    expect(continued.manifest?.maxBytes).toBe(full.manifest?.maxBytes);
    expect(finalizeResearchDispatch(context, { continuation: false }).message).toBe(full.message);
  });
});
