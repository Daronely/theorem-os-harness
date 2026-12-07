import fs from 'node:fs';
import path from 'node:path';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { LOCAL_EXAMPLE_PROOF } from '../src/math/localExample';
import { readMathAgentSkill } from '../src/runtime/codexSkills';
import type { MathAgentOptions, MathAgentSession } from '../src/runtime/agentSession';
import { readSolverRunState, writeSolverRunState } from '../src/solver/archive';
import { buildRunInspection, exportRunPlan } from '../src/solver/inspection';
import { queuePlanApproval } from '../src/solver/humanEdit';
import { directSolverModules } from '../src/solver/modules';
import { publishNativeApprovalPlan } from '../src/solver/planApproval';
import { runResearchLead } from '../src/solver/research';
import { prepareResearchSkill, researchSkillIdentity } from '../src/solver/researchSkill';
import { localExample, solverState } from './helpers/solver';

vi.mock(import('../src/math/mathBuildManifest'), async original => ({
  ...(await original()),
  readMathBuildManifest: vi.fn(),
}));

const roots: string[] = [];
afterEach(() => {
  for (const root of roots.splice(0)) fs.rmSync(root, { recursive: true, force: true });
});

function fixture(
  open: (options: MathAgentOptions, signal: AbortController) => Promise<MathAgentSession>,
  previous?: { turns: number; threadId: string },
  maxTurns = (previous?.turns ?? 0) + 1,
  settings?: {
    review?: true;
    setWaiting?: (waiting: boolean) => void;
    remainingMs?: () => number;
    maxTotalTokens?: number;
    onTailStop?: () => void;
  },
) {
  const { problem, workspace, directory } = localExample('agent-team-transport-');
  roots.push(directory);
  const root = path.resolve('.');
  const identity = researchSkillIdentity(readMathAgentSkill(path.join(root, 'skills/theoremos-research/SKILL.md')));
  const state = solverState(problem, workspace, {
    runId: 'agent-team-transport',
    phase: 'prepared',
    researchMode: 'skill',
    researchSkillWorkflow: 'full',
    researchSkill: identity,
    coordination: 'independent',
    workerCount: 1,
    researchDelegation: { mode: 'team', maxAgents: 3 },
    agentTeam: {
      schema: 'theorem-os.agent-team.v1',
      transport: 'codex-shared',
      workers: [],
      events: [],
      deliveries: [],
      adoptions: [],
      operations: [],
    },
    ...(settings?.review ? { planApproval: true } : {}),
    ...previous,
  });
  const researchSkill = prepareResearchSkill(root, workspace, identity, problem);
  const controller = new AbortController();
  const stateFile = path.join(directory, 'state.json');
  const emit = vi.fn();
  const start = vi.fn((options: MathAgentOptions) => open(options, controller));
  const check = vi.fn(async () => ({
    commit: problem.baseCommit,
    sourceDigest: 'incomplete',
    passed: false,
    verification: {
      schema: 'deepscientist.mathematics.verification-batch/v1' as const,
      status: 'failed' as const,
      sessionId: 'fixture',
      targetCommit: problem.baseCommit,
      results: [],
      events: [],
      startedAt: 0,
      checkedAt: 1,
      durationMs: 1,
    },
  }));
  const run = () =>
    runResearchLead({
      state,
      access: {
        environment: { PATH: ['/usr/bin', path.join(workspace, '.scratch/bin')].join(path.delimiter) },
        researchSkill,
        retrievalRoot: directory,
      },
      modules: {
        ...directSolverModules,
        M1: { ...directSolverModules.M1, open: start },
        M2: { ...directSolverModules.M2, check },
        M3: {
          ...directSolverModules.M3,
          retry: (...args) => {
            const retry = directSolverModules.M3.retry(...args);
            return retry && { ...retry, delayMs: 0 };
          },
        },
      },
      root,
      buildFile: path.join(directory, 'build.json'),
      taskText: 'Prove the frozen targets.',
      executable: 'offline',
      profile: 'offline',
      signal: controller.signal,
      deadline: Infinity,
      maxTurns,
      maxTurnMs: Infinity,
      maxTotalTokens: settings?.maxTotalTokens ?? 0,
      onTailStop: settings?.onTailStop,
      ...(settings?.setWaiting
        ? {
            executionBudget: {
              remainingMs: settings.remainingMs ?? (() => Infinity),
              setWaiting: settings.setWaiting,
            },
          }
        : {}),
      save: () => writeSolverRunState(stateFile, state),
      emit,
    });
  return { run, state, stateFile, start, emit, controller, check };
}

const startupError = 'math_codex_rpc_failed:-32603:thread/start';

describe('shared Codex team startup', () => {
  it('surfaces a native startup failure without creating a host-tools team', async () => {
    const f = fixture(async options => {
      expect(options.sharedProofTeam).toBeDefined();
      throw new Error(startupError);
    });
    await expect(f.run()).rejects.toThrow(startupError);
    expect(f.start).toHaveBeenCalledOnce();
    expect(readSolverRunState(f.stateFile)).toMatchObject({
      turns: 0,
      agentTeam: { transport: 'codex-shared' },
    });
    expect(f.emit.mock.calls.map(([event]) => event)).not.toContain('team_transport_fallback');
  });

  it.each(['host-tools', 'native-agent-control'] as const)(
    'keeps saved %s teams readable without starting their writers',
    async transport => {
      const f = fixture(async () => {
        throw new Error('Historical teams must use their pinned revision.');
      });
      f.state.agentTeam!.transport = transport;
      writeSolverRunState(f.stateFile, f.state);
      await expect(f.run()).rejects.toThrow('math_legacy_collaboration_retired');
      expect(f.start).not.toHaveBeenCalled();
      expect(readSolverRunState(f.stateFile)).toMatchObject({ turns: 0, agentTeam: { transport } });
    },
  );

  it.each(['abort', 'auth', 'prior-turn', 'shutdown-unconfirmed'] as const)('preserves transport on %s', async mode => {
    const error =
      mode === 'auth'
        ? new Error('math_codex_authentication_failed')
        : mode === 'shutdown-unconfirmed'
          ? new Error('math_codex_startup_shutdown_unconfirmed')
          : new Error(startupError);
    const f = fixture(
      async (_options, controller) => {
        if (mode === 'abort') controller.abort(new Error('user cancelled'));
        throw error;
      },
      mode === 'prior-turn' ? { turns: 1, threadId: 'previous-lead' } : undefined,
    );
    await expect(f.run()).rejects.toThrow(mode === 'abort' ? 'user cancelled' : error.message);
    expect(f.start).toHaveBeenCalledOnce();
    expect(readSolverRunState(f.stateFile).agentTeam?.transport).toBe('codex-shared');
    expect(f.emit.mock.calls.map(([event]) => event)).not.toContain('team_transport_fallback');
  });
});

describe('shared team recovery', () => {
  it.each(['transport exit', 'context overflow'] as const)('continues in the same checkout after %s', async failure => {
    const threadId = 'native-lead';
    const sequence: string[] = [];
    let remainingMs = 900_000;
    const f = fixture(
      async options => {
        const reopening = f.start.mock.calls.length > 1;
        const turnCheckpointMs = reopening ? 480_000 : 720_000;
        expect(options.sharedProofTeam).toBeDefined();
        expect(options.threadId).toBeUndefined();
        expect(options.workspace).toBe(f.state.worktree);
        if (process.platform !== 'win32') {
          const shimDirectory = path.join(f.state.worktree, '.scratch/bin');
          expect(options.environment?.PATH?.split(path.delimiter)).toEqual([shimDirectory, '/usr/bin']);
          expect(fs.statSync(path.join(shimDirectory, 'check-lean')).mode & 0o777).toBe(0o755);
        }
        expect(options.turnCheckpointMs).toBe(turnCheckpointMs);
        expect(options.turnTimeoutMs).toBeUndefined();
        let lastError: string | undefined;
        return {
          threadId: reopening ? 'replacement-lead' : threadId,
          get lastError() {
            return lastError;
          },
          close: async () => {
            sequence.push('close');
          },
          interrupt: async () => {},
          stopForFreeze: async () => ({ status: 'stopped' }),
          run: async (message, _id, _workspace, started) => {
            sequence.push(reopening ? 'retry' : 'first');
            started(reopening ? 'native-turn-2' : 'native-turn-1');
            expect(message).toContain(JSON.stringify({ remainingRunMs: remainingMs, turnCheckpointMs }));
            if (reopening) return 'completed';
            remainingMs = 600_000;
            lastError =
              failure === 'transport exit'
                ? 'math_codex_transport_closed:process_exit:code=9:signal=none'
                : 'math_model_context_window_exceeded';
            throw new Error(lastError);
          },
        };
      },
      undefined,
      2,
      { remainingMs: () => remainingMs, setWaiting: vi.fn() },
    );
    await f.run();
    expect(sequence).toEqual(['first', 'close', 'retry', 'close']);
    expect(readSolverRunState(f.stateFile)).toMatchObject({
      threadId: 'replacement-lead',
      previousThreadIds: [threadId],
      turns: 2,
      agentTeam: { transport: 'codex-shared' },
    });
  });
});

describe('shared team tail stop', () => {
  it.each([
    { name: 'one no-op in the tail', afterTurn3: 30_000, expectedTurns: 3, noOpTurns: 1 },
    { name: 'two no-ops after a checkpoint', afterTurn3: 90_001, expectedTurns: 4, noOpTurns: 2 },
    { name: 'continued progress in the tail', afterTurn3: 30_000, editOnTurn3: true, expectedTurns: 5 },
  ])('handles $name', async ({ afterTurn3, editOnTurn3, expectedTurns, noOpTurns }) => {
    let remainingMs = 900_000;
    const onTailStop = vi.fn();
    const f = fixture(
      async () => ({
        threadId: 'native-lead',
        close: async () => {},
        interrupt: async () => {},
        stopForFreeze: async () => ({ status: 'stopped' }),
        run: async (_message, _id, workspace, started) => {
          const turn = f.state.turns;
          started(`native-turn-${turn}`);
          const notes = path.join(workspace, 'RESEARCH.md');
          if (turn === 1) {
            remainingMs = 93_000;
            return 'checkpoint';
          }
          if (turn === 2) fs.writeFileSync(notes, 'Saved the verified argument and remaining obstruction.\n');
          if (turn === 3) remainingMs = afterTurn3;
          if (editOnTurn3 && turn >= 3) fs.appendFileSync(notes, `Verified experiment ${turn}.\n`);
          return 'completed';
        },
      }),
      undefined,
      5,
      { remainingMs: () => remainingMs, setWaiting: vi.fn(), onTailStop },
    );
    expect(await f.run()).toBeUndefined();
    expect(f.state.turns).toBe(expectedTurns);
    expect(f.emit).toHaveBeenCalledWith('turn_checkpoint', expect.objectContaining({ turn: 1 }));
    const stops = f.emit.mock.calls.filter(([event]) => event === 'research_tail_stopped');
    expect(stops).toEqual(
      noOpTurns
        ? [['research_tail_stopped', { workerId: 'solver', remainingMs, consecutiveNoOpTurns: noOpTurns }]]
        : [],
    );
    expect(onTailStop).toHaveBeenCalledTimes(noOpTurns ? 1 : 0);
  });
});

describe('native Lead plan approval', () => {
  it('stops the planning writer, waits for the exact version, then starts a proof thread without the planning tool', async () => {
    const setWaiting = vi.fn();
    const close = vi.fn(async () => {});
    const stopForFreeze = vi.fn(async () => ({ status: 'stopped' as const }));
    const f = fixture(
      async options => {
        const planning = f.start.mock.calls.length === 1;
        expect(options.threadId).toBeUndefined();
        expect(Boolean(options.readOnlyWorkspace)).toBe(planning);
        expect(options.sharedProofTeam).toBeDefined();
        if (planning)
          expect(options.tools!.definitions).toMatchObject([
            { name: 'theoremos_team', inputSchema: { properties: { operation: { const: 'publish_plan' } } } },
          ]);
        else expect(options.tools).toBeUndefined();
        return {
          threadId: planning ? 'native-plan-lead' : 'native-proof-lead',
          close,
          interrupt: async () => {},
          stopForFreeze,
          run: async (message, _id, workspace, started) => {
            const turnId = planning ? 'plan-turn' : 'proof-turn';
            started(turnId);
            if (!planning) {
              expect(message).toContain('The human approved plan version');
              expect(message).toContain('Verify the available identity lemma.');
              expect(message).toContain('Check the identity.');
              expect(message).not.toMatch(/theoremos_team|publish_plan/u);
              fs.writeFileSync(
                path.join(workspace, f.state.problem.projectRelative, f.state.problem.ownedFiles[0]!),
                LOCAL_EXAMPLE_PROOF,
              );
              return 'completed';
            }
            expect(message).toContain('This turn is for planning only');
            expect(message).toMatch(/theoremos_team[^.\n]*publish_plan/u);
            const context = { threadId: 'native-plan-lead', turnId, signal: f.controller.signal };
            const call = (callId: string, args: unknown) =>
              options.tools!.call('theoremos_team', args, { ...context, callId });
            for (const operation of ['submit', 'yield', 'adopt'])
              await expect(call('retired-' + operation, { operation })).rejects.toThrow();
            const goal = {
              theoremName: f.state.problem.targets[0]!.theoremName,
              objective: 'Use the left identity.',
            };
            await expect(call('incomplete', { operation: 'publish_plan', goals: [goal] })).rejects.toThrow(
              'math_team_plan_targets_mismatch',
            );
            const goals = f.state.problem.targets.map(target => ({
              theoremName: target.theoremName,
              objective: 'Check the identity.',
            }));
            expect(
              await call('publish', {
                operation: 'publish_plan',
                goals,
                investigations: ['Verify the available identity lemma.'],
              }),
            ).toMatchObject({ ok: true, status: 'pending', planVersion: expect.any(String) });
            expect(options.requestGate?.checkpoint?.()).toBe(true);
            return 'checkpoint';
          },
        };
      },
      undefined,
      2,
      { review: true, setWaiting },
    );
    const running = f.run();
    await vi.waitFor(() => expect(setWaiting).toHaveBeenCalledWith(true));
    expect(stopForFreeze).toHaveBeenCalledOnce();
    expect(stopForFreeze.mock.invocationCallOrder[0]).toBeLessThan(setWaiting.mock.invocationCallOrder[0]!);
    expect(close).toHaveBeenCalledOnce();
    expect(f.start).toHaveBeenCalledOnce();
    expect(f.check).not.toHaveBeenCalled();
    const pending = readSolverRunState(f.stateFile);
    const plan = exportRunPlan(pending);
    expect(plan.tasks.map(task => task.kind)).toEqual(['goal', 'goal', 'research']);
    expect(buildRunInspection(pending)).toMatchObject({
      agentTeam: { transport: 'codex-shared' },
      planApproval: { status: 'pending', planVersion: plan.baseVersion },
    });
    await expect(queuePlanApproval(f.stateFile, { id: 'stale', planVersion: 'other-version' })).rejects.toThrow(
      'math_plan_approval_version_conflict',
    );
    expect(f.start).toHaveBeenCalledOnce();
    await queuePlanApproval(f.stateFile, { id: 'approval', planVersion: plan.baseVersion });
    await running;
    expect(setWaiting.mock.calls).toEqual([[true], [false]]);
    expect(f.start).toHaveBeenCalledTimes(2);
    expect(stopForFreeze).toHaveBeenCalledTimes(2);
    expect(f.check).toHaveBeenCalledOnce();
    expect(stopForFreeze.mock.invocationCallOrder[1]).toBeLessThan(f.check.mock.invocationCallOrder[0]!);
    const approved = readSolverRunState(f.stateFile);
    expect(approved).toMatchObject({
      threadId: 'native-proof-lead',
      previousThreadIds: ['native-plan-lead'],
      cooperation: { planApproval: { proofThreadSeparated: true } },
    });
    expect(buildRunInspection(approved).planApproval).toMatchObject({
      status: 'approved',
      approvedId: 'approval',
      approvedVersion: plan.baseVersion,
    });
  });

  function saveStoppedPlan(f: ReturnType<typeof fixture>) {
    f.state.phase = 'finished';
    const goals = f.state.problem.targets.map(target => ({
      theoremName: target.theoremName,
      objective: 'Check the identity.',
    }));
    const { planVersion } = publishNativeApprovalPlan(
      f.state,
      { operation: 'publish_plan', goals },
      () => writeSolverRunState(f.stateFile, f.state),
      f.emit,
    );
    return planVersion;
  }

  it('reopens a stopped approval wait without starting a second planning turn', async () => {
    const stoppedThread = 'saved-planning-thread';
    const setWaiting = vi.fn();
    const f = fixture(
      async options => {
        expect(options.threadId).toBeUndefined();
        expect(options.readOnlyWorkspace).toBeUndefined();
        expect(options.tools).toBeUndefined();
        return {
          threadId: 'new-proof-thread',
          close: async () => {},
          interrupt: async () => {},
          stopForFreeze: async () => ({ status: 'stopped' }),
          run: async (message, _id, _workspace, started) => {
            expect(message).toContain('The human approved plan version');
            started('proof-turn');
            return 'completed';
          },
        };
      },
      { turns: 1, threadId: stoppedThread },
      2,
      { review: true, setWaiting },
    );
    const planVersion = saveStoppedPlan(f);
    await expect(queuePlanApproval(f.stateFile, { id: 'before-resume', planVersion })).rejects.toThrow(
      'math_plan_approval_run_inactive',
    );
    const running = f.run();
    let approvalQueued = false;
    try {
      await vi.waitFor(() => expect(setWaiting).toHaveBeenCalledWith(true));
      expect(f.start).not.toHaveBeenCalled();
      const receipt = await queuePlanApproval(f.stateFile, { id: 'after-resume', planVersion });
      approvalQueued = true;
      expect(receipt).toMatchObject({ status: 'queued' });
    } finally {
      if (!approvalQueued) {
        f.controller.abort();
        await running.catch(() => {});
      }
    }
    await running;
    expect(f.start).toHaveBeenCalledOnce();
    expect(buildRunInspection(readSolverRunState(f.stateFile)).planApproval).toMatchObject({
      status: 'approved',
      approvedVersion: planVersion,
    });
  });

  it.each([false, true])(
    'only resumes a saved proof thread when it is known to be separate from planning (separated=%s)',
    async separated => {
      const savedThread = 'saved-active-thread';
      const f = fixture(
        async options => {
          expect(options.threadId).toBe(separated ? savedThread : undefined);
          expect(options.tools).toBeUndefined();
          return {
            threadId: separated ? savedThread : 'new-proof-thread',
            close: async () => {},
            interrupt: async () => {},
            stopForFreeze: async () => ({ status: 'stopped' }),
            run: async (message, _id, _workspace, started) => {
              expect(message).toContain('The human approved plan version');
              started('proof-turn');
              return 'completed';
            },
          };
        },
        { turns: 2, threadId: savedThread },
        3,
        { review: true },
      );
      const version = saveStoppedPlan(f);
      Object.assign(f.state.cooperation!.planApproval!, {
        approvedId: 'approval',
        approvedVersion: version,
        approvedAt: Date.now(),
        ...(separated && { proofThreadSeparated: true }),
      });
      writeSolverRunState(f.stateFile, f.state);
      await f.run();
      expect(f.start).toHaveBeenCalledOnce();
      const resumed = readSolverRunState(f.stateFile);
      expect(resumed.cooperation?.planApproval?.proofThreadSeparated).toBe(true);
      expect(resumed.previousThreadIds ?? []).toEqual(separated ? [] : [savedThread]);
    },
  );

  it.each(['turns', 'tokens', 'time'])('settles a pending plan with no %s allowance', async limit => {
    const setWaiting = vi.fn(() => f.controller.abort(new Error('unexpected wait behind exhausted budget')));
    const f = fixture(
      async () => {
        throw new Error('unexpected model dispatch');
      },
      { turns: 1, threadId: 'saved-planning-thread' },
      limit === 'turns' ? 1 : 2,
      {
        review: true,
        setWaiting,
        maxTotalTokens: limit === 'tokens' ? 100 : undefined,
        remainingMs: () => (limit === 'time' ? 0 : Infinity),
      },
    );
    if (limit === 'tokens') {
      f.state.usage = { totalTokens: 100 };
      f.state.usageAccounting = { startedTurns: 1, reportedTurns: 1, pending: false, incomplete: false };
    }
    const planVersion = saveStoppedPlan(f);
    await expect(f.run()).resolves.toBeUndefined();
    expect(f.emit).toHaveBeenCalledWith('plan_approval_unanswered', expect.objectContaining({ planVersion }));
    expect(setWaiting).not.toHaveBeenCalled();
    expect(f.start).not.toHaveBeenCalled();
  });
});
