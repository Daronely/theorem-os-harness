import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import crypto from 'node:crypto';
import { afterEach, describe, expect, it, vi } from 'vitest';

vi.mock('../src/math/nativeProcess', async importOriginal => {
  const addon = process.env.THEOREMOS_TEST_PROCESS_ADDON;
  if (!addon) return importOriginal();
  const handle = { exports: {} };
  process.dlopen(handle, addon);
  return { nativeProcess: handle.exports };
});
import { bootstrapLeanTask } from '../src/math/leanTask';
import { mathDigest } from '../src/math/mathRuntimeIo';
import { readMathAgentSkill } from '../src/runtime/agentSkills';
import type { MathAgentOptions, MathAgentSession } from '../src/runtime/agentSession';
import type { NativeAgentControlConnection } from '../src/runtime/nativeAgentControl';
import { AgentResearchTeam } from '../src/solver/agentTeam';
import { readAgentTeamProofDelivery } from '../src/solver/agentTeamProof';
import { agentTeamOverview } from '../src/solver/agentTeamViews';
import { readSolverRunState, writeSolverRunState } from '../src/solver/archive';
import { directSolverModules } from '../src/solver/modules';
import { readSolverProblem } from '../src/solver/problem';
import { personalExpertCardsDigest } from '../src/solver/personalExperts';
import { prepareResearchSkill, researchSkillIdentity } from '../src/solver/researchSkill';
import { deferred } from './helpers/async';
import { temporaryDirectory } from './helpers/files';
import { solverState } from './helpers/solver';
import { createWebWorkerBridge } from '../apps/web/workerBridge';

vi.mock('../src/math/mathBuildManifest', async importOriginal => ({
  ...(await importOriginal<typeof import('../src/math/mathBuildManifest')>()),
  readMathBuildManifest: vi.fn(),
}));

type Json = Record<string, any>;
const fixtures: ReturnType<typeof fixture>[] = [];
const ROOT = '00000000-0000-4000-8000-000000000001';

/** Only model execution is controlled; task state, worktree isolation, source freezing and Lean checks are real. */
function fixture({
  earlyCompletion = false,
  beforeOpen,
  beforeVerification,
  emit = () => {},
}: {
  earlyCompletion?: boolean;
  beforeOpen?: () => Promise<void>;
  beforeVerification?: () => Promise<void>;
  emit?: (name: string, payload: Json) => void;
} = {}) {
  const directory = temporaryDirectory('native-team-lifecycle-'),
    root = path.resolve('.');
  const receipt = bootstrapLeanTask(path.join(directory, 'primary'), {
    task: 'Prove the frozen statement.',
    source: 'namespace NativeTeam\ntheorem original : True := by sorry\nend NativeTeam\n',
  });
  const problem = readSolverProblem(receipt.workspaceRoot, receipt.activeProblemPath);
  const identity = researchSkillIdentity(readMathAgentSkill(path.join(root, 'skills/theoremos-research/SKILL.md')));
  const state = solverState(problem, receipt.workspaceRoot, {
    runId: 'native-team-lifecycle',
    phase: 'running',
    environmentDigest: mathDigest('Lean standard environment'),
    model: 'unused',
    effort: 'high',
    researchMode: 'skill',
    researchSkillWorkflow: 'full',
    researchSkill: identity,
    researchDelegation: { mode: 'team', maxAgents: 3 },
    workerCount: 1,
    coordination: 'independent',
    agentTeam: {
      schema: 'theorem-os.agent-team.v1',
      transport: 'native-agent-control',
      workers: [],
      events: [],
      deliveries: [],
      adoptions: [],
      operations: [],
    },
    requestUsageAccounting: { startedRequests: 0, reportedRequests: 0, pendingRequests: 0, incomplete: false },
  });
  const skill = prepareResearchSkill(root, state.worktree, identity, problem);
  const toolchain = path.join(os.homedir(), '.elan/toolchains/leanprover--lean4---v4.33.0');
  const environment = {
    PATH: `${toolchain}/bin:${path.dirname(process.execPath)}:/usr/bin:/bin`,
    ELAN_HOME: path.join(os.homedir(), '.elan'),
    LEAN_PATH: '',
    LEAN_SYSROOT: '',
    DEEPSCIENTIST_MATH_SANDBOX_BACKEND: 'bwrap',
    DEEPSCIENTIST_MATH_ENV_FILE: path.join(directory, 'missing.env'),
  };
  const controller = new AbortController();
  const sessions: {
    session: MathAgentSession;
    options: MathAgentOptions;
    started: ReturnType<typeof deferred>;
    outcome: ReturnType<typeof deferred<string>>;
    stopGate: ReturnType<typeof deferred>;
    native: (operation: string, payload: Json) => Promise<Json>;
    complete: (stop?: boolean) => Promise<void>;
    inputs: Json[];
    turnId: string;
    message?: string;
    id: string;
  }[] = [];
  const modules = {
    ...directSolverModules,
    M1: {
      ...directSolverModules.M1,
      open: async (options: MathAgentOptions) => {
        await beforeOpen?.();
        const config = options.nativeAgentControl!;
        const threadId = options.threadId ?? String(config.bootstrap!.threadId);
        const id = options.environment!.DEEPSCIENTIST_MATH_WORKER_ID!,
          turnId = crypto.randomUUID();
        const agentPath = '/root/' + id;
        const info = {
          sessionId: ROOT,
          agent: { threadId, metadata: { agentId: threadId, agentPath }, status: 'pending_init' },
          configSnapshot: { cwd: options.workspace },
        };
        const inputs: Json[] = [];
        const connection: NativeAgentControlConnection = {
          info,
          request: vi.fn(async () => ({})),
          update: vi.fn(async value => ({ acceptedSequence: value.sequence })),
          input: vi.fn(async value => {
            inputs.push(value);
            return { accepted: true, threadId, submissionId: turnId, turn: { id: turnId } };
          }),
        };
        const native = async (operation: string, payload: Json) =>
          config.request(
            { version: 1, sessionId: ROOT, threadId, operationId: crypto.randomUUID(), operation, payload },
            connection,
            { signal: new AbortController().signal },
          );
        await native('attach', { threadId, sessionId: ROOT });
        await config.bound?.(connection);
        const started = deferred(),
          outcome = deferred<string>(),
          stopGate = deferred();
        let settled = false,
          didRun = false;
        const abort = () => {
          outcome.resolve('interrupted');
          stopGate.resolve();
        };
        options.signal?.addEventListener('abort', abort, { once: true });
        const session: MathAgentSession = {
          threadId,
          nativeAgentControl: connection,
          usageSource: 'upstream-requests',
          nativeConfiguration: {
            source: 'thread-start-overrides',
            overrides: {
              includeSkillInstructions: false,
              deferMailboxPreemption: true,
              rootAgentUsageHintText: '',
              subagentUsageHintText: '',
            },
          },
          get lastCompletedResponse() {
            return settled ? { turnId, text: 'Saved an advisory research result.' } : undefined;
          },
          run: async (message, _messageId, _workspace, onStarted) => {
            didRun = true;
            current.message = message;
            await native('admitTurn', { threadId, turnId });
            if (earlyCompletion) {
              await native('turnFinished', {
                outcome: { threadId, turnId, status: { completed: 'Finished before input receipt.' } },
              });
              outcome.resolve('completed');
              stopGate.resolve();
            }
            onStarted(turnId);
            started.resolve();
            try {
              return await outcome.promise;
            } finally {
              settled = true;
            }
          },
          interrupt: async () => {
            abort();
          },
          stopForFreeze: async () => {
            if (!didRun) return { status: 'stopped' };
            await stopGate.promise;
            return settled ? { status: 'stopped' } : { status: 'unconfirmed', reason: 'turn-not-settled' };
          },
          close: async () => {
            options.signal?.removeEventListener('abort', abort);
            await config.disconnected?.(connection);
          },
        };
        const current = {
          session,
          options,
          started,
          outcome,
          stopGate,
          inputs,
          turnId,
          native,
          id,
          message: undefined as string | undefined,
          complete: async (stop = true) => {
            await native('turnFinished', { outcome: { threadId, turnId, status: { completed: 'Advisory result.' } } });
            outcome.resolve('completed');
            if (stop) stopGate.resolve();
          },
        };
        sessions.push(current);
        return session;
      },
    },
  };
  const team = new AgentResearchTeam({
    state,
    root,
    taskText: 'Prove the frozen statement.',
    leadAccess: {
      environment,
      retrievalRoot: path.join(state.worktree, problem.projectRelative),
      researchSkill: skill,
    },
    modules,
    executable: 'offline-fixture',
    profile: 'offline-fixture',
    signal: controller.signal,
    maxAgents: 3,
    maxTurns: Infinity,
    maxTurnMs: Infinity,
    maxTotalTokens: 0,
    remainingMs: () => Infinity,
    save: () => writeSolverRunState(path.join(directory, 'state.json'), state),
    emit,
    exclusiveCheck: async operation => {
      await beforeVerification?.();
      return operation();
    },
  });
  const rootOptions = team.nativeAgentControlOptions()!;
  const rootConnection: NativeAgentControlConnection = {
    info: {
      sessionId: ROOT,
      agent: { threadId: ROOT, metadata: { agentId: ROOT, agentPath: '/root' }, status: 'running' },
      configSnapshot: { cwd: state.worktree },
    },
    request: vi.fn(async () => ({})),
    update: vi.fn(async value => ({ acceptedSequence: value.sequence })),
    input: vi.fn(async () => ({})),
  };
  const native = (
    operation: string,
    payload: Json,
    operationId = crypto.randomUUID(),
    signal = new AbortController().signal,
  ) =>
    rootOptions.request(
      { version: 1, sessionId: ROOT, threadId: ROOT, operation, operationId, payload },
      rootConnection,
      { signal },
    );
  let toolCalls = 0;
  const tool = (operation: Json, actor = 'lead', channel = team) =>
    channel.tools(actor).call('theoremos_team', operation, {
      threadId:
        actor === 'lead' ? ROOT : state.agentTeam!.workers.find(worker => worker.id === actor)!.native!.threadId,
      turnId: actor === 'lead' ? 'root-turn' : sessions.findLast(item => item.id === actor)!.turnId,
      callId: 'tool-' + ++toolCalls,
      signal: controller.signal,
    }) as Promise<Json>;
  const spawn = async (
    name: string,
    message = 'Profiles: D006, prover\nInvestigate a complementary helper.',
    signal?: AbortSignal,
    messageKind: 'plaintext' | 'encrypted' = 'plaintext',
    initialHistory?: unknown,
  ) => {
    await native('attach', { threadId: ROOT, sessionId: ROOT });
    await rootOptions.bound?.(rootConnection);
    const source = { subagent: { thread_spawn: { parent_thread_id: ROOT, agent_path: '/root/' + name, depth: 1 } } };
    return native(
      'spawn',
      {
        caller: ROOT,
        source,
        bootstrap: {
          version: 1,
          sessionId: ROOT,
          threadId: null,
          source,
          config: { cwd: state.worktree, model: state.model, reasoningEffort: state.effort },
          ...(initialHistory === undefined ? {} : { initialHistory }),
        },
        input: { kind: 'message', mode: 'triggerTurn', message: { kind: messageKind, text: message } },
        startOptions: { parentTurnId: 'root-turn' },
      },
      crypto.randomUUID(),
      signal,
    );
  };
  const f = {
    directory,
    state,
    team,
    sessions,
    controller,
    native,
    tool,
    spawn,
    source: (worktree: string) => path.join(worktree, problem.projectRelative, 'Submission.lean'),
  };
  fixtures.push(f);
  return f;
}

afterEach(async () => {
  for (const f of fixtures.splice(0)) {
    f.controller.abort();
    for (const session of f.sessions) {
      session.outcome.resolve('interrupted');
      session.stopGate.resolve();
    }
    await f.team.close().catch(error => {
      if (!f.state.agentTeam!.workers.some(worker => worker.writerStopUnconfirmed)) throw error;
    });
    fs.rmSync(f.directory, { recursive: true, force: true });
  }
});

describe('native AgentControl preserves the mathematical team lifecycle', () => {
  it('projects native activity, finding-based dispatch, and stable checked delivery and adoption evidence', async () => {
    const f = fixture(),
      output = path.join(f.directory, 'view.json');
    const stateFile = output + '.runtime/state.json';
    fs.mkdirSync(path.dirname(stateFile));
    const bridge = createWebWorkerBridge({ webRunId: 'web-native-team', output, directory: f.directory });
    const capture = async () => {
      writeSolverRunState(stateFile, f.state);
      return (await bridge.capture()).observation;
    };
    expect((await capture()).inspection.nativeTeam).toMatchObject({ memberCount: 0, tasks: [], findings: [] });
    await f.spawn('producer', 'Prove the helper.');
    const [producer] = f.state.agentTeam!.workers;
    const producerTask = producer!.tasks[0]!,
      session = f.sessions[0]!;
    expect((await capture()).inspection.nativeTeam?.tasks).toMatchObject([{ id: producerTask.id, status: 'running' }]);
    const sent = await session.native('send', {
      caller: producer!.native!.threadId,
      target: { kind: 'id', threadId: ROOT },
      input: {
        kind: 'message',
        mode: 'queueOnly',
        message: { kind: 'plaintext', text: 'Use the candidate hypothesis True.' },
      },
    });
    const ref = 'message:' + sent.result.submissionId;
    const received = (await capture()).inspection.nativeTeam!;
    expect(received.findings).toContainEqual(
      expect.objectContaining({ ref, from: 'producer', to: 'lead', status: 'accepted' }),
    );
    expect(received.tasks[0]!.reassignment).toBeUndefined();
    await f.spawn('consumer', 'Profiles: engineer\nBased on: ' + ref + '\nTest the consumer with the proposed input.');
    const [, consumer] = f.state.agentTeam!.workers;
    const consumerTask = consumer!.tasks[0]!,
      originalThread = consumer!.native!.threadId;
    expect(
      (await capture()).inspection.nativeTeam?.tasks.find(task => task.id === consumerTask.id)?.reassignment,
    ).toEqual({ ref, revision: 1 });
    const source = fs
      .readFileSync(f.source(producer!.worktree), 'utf8')
      .replace('theorem original', 'theorem helper : True := by trivial\ntheorem original');
    fs.writeFileSync(f.source(producer!.worktree), source);
    await f.tool(
      {
        operation: 'submit',
        summary: 'The helper is ready.',
        declarations: [{ file: 'Submission.lean', name: 'NativeTeam.helper', type: 'True' }],
      },
      'producer',
    );
    expect((await capture()).inspection.nativeTeam?.tasks.find(task => task.id === producerTask.id)?.status).toBe(
      'stopping',
    );
    await session.complete();
    await expect.poll(() => f.state.agentTeam!.deliveries.length, { timeout: 30_000 }).toBe(1);
    const first = await capture(),
      delivered = first.inspection.nativeTeam!.deliveries[0]!;
    expect(delivered).toMatchObject({
      taskId: producerTask.id,
      proof: {
        sources: [{ file: 'Submission.lean', source }],
        declarations: [{ name: 'NativeTeam.helper', receipts: [{ status: 'kernel_verified' }] }],
      },
    });
    const draft = 'theorem downstream : True := by exact helper\n';
    fs.writeFileSync(
      f.source(consumer!.worktree),
      fs.readFileSync(f.source(consumer!.worktree), 'utf8').replace('end NativeTeam', draft + 'end NativeTeam'),
    );
    expect(await f.tool({ operation: 'yield', reason: 'Waiting for helper.' }, 'consumer')).toMatchObject({ ok: true });
    await f.sessions.find(item => item.id === 'consumer')!.complete();
    await expect.poll(() => f.team.hasActiveWorkers, { timeout: 30_000 }).toBe(false);
    expect(consumerTask.status).toBe('paused');
    expect(await f.tool({ operation: 'adopt', deliveryId: delivered.id, targetId: 'consumer' })).toMatchObject({
      ok: true,
    });
    const adoption = f.state.agentTeam!.adoptions.at(-1)!;
    await expect.poll(() => ['completed', 'failed'].includes(adoption.status), { timeout: 30_000 }).toBe(true);
    expect(adoption.status, adoption.error).toBe('completed');
    const latest = await capture();
    expect(latest.sequence).toBeGreaterThan(first.sequence);
    expect(latest.inspection.nativeTeam!.deliveries[0]).toEqual(delivered);
    expect(latest.inspection.nativeTeam!.adoptions[0]).toMatchObject({
      targetId: 'consumer',
      deliveryId: delivered.id,
      status: 'completed',
      receiptId: expect.any(String),
      proof: { sources: [{ source: expect.stringContaining(draft) }] },
    });
    // The same delivery and commit do not prove adoption in another member's worktree.
    adoption.targetId = 'producer';
    const otherMember = (await capture()).inspection.nativeTeam!.adoptions[0]!;
    expect(otherMember.proof).toBeUndefined();
    expect(otherMember.receiptId).toBeUndefined();
    adoption.targetId = 'consumer';
    // Older completed records use the same finalized receipt, found via the persisted checked intent.
    f.state.agentTeam!.adoptions[0]!.receiptId = undefined;
    expect((await capture()).inspection.nativeTeam!.adoptions[0]).toEqual(latest.inspection.nativeTeam!.adoptions[0]);

    await f.native('send', {
      caller: ROOT,
      target: { kind: 'id', threadId: originalThread },
      input: { kind: 'message', mode: 'triggerTurn', message: { kind: 'plaintext', text: consumerTask.message } },
      startOptions: {},
    });
    expect(consumer!.native!.threadId).toBe(originalThread);
    expect(consumer!.tasks.map(task => task.id)).toEqual([consumerTask.id]);
    const resumed = fs.readFileSync(f.source(consumer!.worktree), 'utf8');
    expect(resumed).toContain(draft);
    expect(resumed).toContain('theorem helper : True := by trivial');
  }, 90_000);

  it.each([
    ['fresh', 'New'],
    ['unknown', undefined],
    ['unknown', { Resumed: {} }],
  ])('does not infer parent inspection for %s child history (%j)', async (expected, initialHistory) => {
    const f = fixture(),
      parent = (f.team.archive.leadExposures = [
        {
          deliveryId: 'a'.repeat(64),
          taskId: 'draft',
          agentId: 'author',
          commit: f.state.problem.baseCommit,
          kind: 'inspected',
          at: '2026-01-01',
        },
        {
          deliveryId: 'b'.repeat(64),
          taskId: 'merged',
          agentId: 'author',
          commit: f.state.problem.baseCommit,
          kind: 'adopted',
          at: '2026-01-02',
        },
      ]);
    await f.spawn('reviewer', 'Review this claim.', undefined, 'plaintext', initialHistory);
    const worker = f.team.archive.workers[0]!;
    expect(worker.exposures).toEqual([parent[1]]);
    expect(worker.native!.spawnHistory).toBe(expected);
    const saved = readSolverRunState(path.join(f.directory, 'state.json'));
    // Old records have no frozen exposure snapshot; never reconstruct it from later Lead activity.
    delete saved.agentTeam!.workers[0]!.native!.spawnHistory;
    expect(agentTeamOverview(saved).workers[0]?.nativeIdentity?.spawnHistory).toBe('unknown');
  });
  it.each([
    ['Profiles: lead', /math_team_profile_reserved/],
    ['Profiles: , ', /math_team_profile_unresolved: empty Profiles: header/],
    ['Profiles: asset:unselected', /math_team_profile_unresolved: .*asset:unselected/],
    [
      'Profiles: prover (Lean prover, Mathlib).',
      /math_team_profile_unresolved: .*Lean prover.*Mathlib.*Profiles: prover.*body/,
    ],
  ])('rejects %s before reserving a place or steering a member', async (header, feedback) => {
    const f = fixture(),
      bad = header + '\nInvestigate the interface.';
    await expect(f.spawn('analyst', bad)).rejects.toThrow(feedback);
    expect(f.state.agentTeam!.workers).toHaveLength(0);
    expect(f.sessions).toHaveLength(0);
    await f.spawn('analyst', 'Profiles: prover\nUse your Mathlib expertise to check the interface.');
    const worker = f.state.agentTeam!.workers[0],
      task = worker.tasks[0];
    await expect(
      f.native('send', {
        caller: ROOT,
        target: { kind: 'id', threadId: worker.native!.threadId },
        input: { kind: 'message', mode: 'triggerTurn', message: { kind: 'plaintext', text: bad } },
        startOptions: {},
      }),
    ).rejects.toThrow(feedback);
    expect(task.objectiveRevision).toBe(1);
    expect(task.profileEvidence?.loaded).toEqual(['prover']);
    expect(f.sessions[0].inputs).toHaveLength(0);
  });

  it('accepts the upstream Direct encrypted message shape for spawn and new-task followup without changing codec or attribution', async () => {
    const f = fixture(),
      message = 'Profiles: D006, prover\nNATIVE_WORKER_TEST Read the fixed skill and inspect the fixture.';
    await f.spawn('analyst', message, undefined, 'encrypted');
    const worker = f.state.agentTeam!.workers[0];
    expect(worker.tasks[0].message).toBe(message);
    expect(worker.tasks[0].profileEvidence?.loaded).toEqual(expect.arrayContaining(['D006', 'prover']));
    expect(f.sessions[0].options.nativeAgentControl!.initialInput).toMatchObject({
      author: '/root',
      input: { kind: 'message', mode: 'triggerTurn', message: { kind: 'encrypted', text: message } },
      startOptions: { parentTurnId: 'root-turn' },
    });
    await f.sessions[0].complete();
    await expect.poll(() => f.team.hasActiveWorkers).toBe(false);
    const followup = 'Profiles: engineer\nNATIVE_FOLLOWUP_TEST Inspect the next interface.';
    const input = { kind: 'message', mode: 'triggerTurn', message: { kind: 'encrypted', text: followup } };
    await f.native('send', {
      caller: ROOT,
      target: { kind: 'id', threadId: worker.native!.threadId },
      input,
      startOptions: { parentTurnId: 'root-followup-turn', initiatingAgentPath: '/root' },
    });
    expect(worker.tasks).toHaveLength(2);
    expect(worker.tasks[1].message).toBe(followup);
    expect(f.sessions[1].options.nativeAgentControl!.initialInput).toEqual({
      author: '/root',
      input,
      startOptions: { parentTurnId: 'root-followup-turn', initiatingAgentPath: '/root' },
    });
  });

  it('reaps an unaccepted spawn and does not relaunch it from a queued task after cancellation', async () => {
    const opening = deferred(),
      f = fixture({ beforeOpen: () => opening.promise }),
      caller = new AbortController();
    const spawn = f.spawn('analyst', undefined, caller.signal);
    void spawn.catch(() => {});
    await expect.poll(() => f.state.agentTeam!.workers.length).toBe(1);
    caller.abort(new Error('parent-cancelled-before-acceptance'));
    opening.resolve();
    await expect(spawn).rejects.toThrow();
    await expect.poll(() => f.team.hasActiveWorkers).toBe(false);
    const worker = f.state.agentTeam!.workers[0];
    expect(worker.status).toBe('stopped');
    expect(worker.native!.submissionId).toBeUndefined();
    expect(worker.tasks[0].status).toBe('cancelled');
    expect(worker.writerStopUnconfirmed).toBeUndefined();
  });

  it('rejects a late spawn when the run has stopped before a worker is scheduled', async () => {
    const f = fixture();
    f.controller.abort(new Error('run-stopped'));
    const spawn = f.spawn('analyst').then(
      () => 'accepted',
      error => (error as Error).message,
    );
    const nextTick = new Promise(resolve => setImmediate(() => resolve('still pending')));
    expect(await Promise.race([spawn, nextTick])).toBe('math_team_dispatch_stopped');
    expect(f.state.agentTeam!.workers).toEqual([]);
    expect(f.sessions).toEqual([]);
  });

  it('releases the failed startup seat for other native assignments', async () => {
    let opens = 0;
    const f = fixture({
      beforeOpen: async () => {
        if (++opens === 1) throw new Error('worker-start-failed');
      },
    });
    await expect(f.spawn('broken')).rejects.toThrow();
    await f.spawn('analyst');
    await expect(f.spawn('prover')).resolves.toMatchObject({
      result: { agent: { metadata: { agentPath: '/root/prover' } } },
    });
    expect(f.state.agentTeam!.workers[0]).toMatchObject({
      status: 'stopped',
      tasks: [{ status: 'failed', error: 'worker-start-failed' }],
    });
  });

  it('holds the seat and the workspace when a failed startup could not confirm writer shutdown', async () => {
    let opens = 0;
    const f = fixture({
      beforeOpen: async () => {
        if (++opens === 1) throw new Error('math_codex_startup_shutdown_unconfirmed');
      },
    });
    await expect(f.spawn('broken')).rejects.toThrow();
    const worker = f.state.agentTeam!.workers[0];
    expect(worker.writerStopUnconfirmed).toMatchObject({ reason: 'math_codex_startup_shutdown_unconfirmed' });
    expect(worker.tasks[0].researchArtifactId).toBeUndefined();
    expect(
      readSolverRunState(path.join(f.directory, 'state.json')).agentTeam!.workers[0].writerStopUnconfirmed,
    ).toEqual(worker.writerStopUnconfirmed);
    await f.spawn('analyst');
    await expect(f.spawn('prover')).rejects.toThrow('math_team_capacity_exceeded');
    await expect(f.team.restore()).rejects.toThrow('math_writer_stop_unconfirmed:broken');
  });

  it('rejects a followup promptly while the previous writer is still stopping', async () => {
    const f = fixture();
    await f.spawn('analyst');
    const worker = f.state.agentTeam!.workers[0]!,
      session = f.sessions[0]!;
    await session.complete(false);
    await expect.poll(() => worker.activity).toBe('stopping');
    await expect(
      f.native('send', {
        caller: ROOT,
        target: { kind: 'id', threadId: worker.native!.threadId },
        input: { kind: 'message', mode: 'triggerTurn', message: { kind: 'plaintext', text: 'Continue the work.' } },
      }),
    ).rejects.toThrow('math_team_native_member_busy');
    expect(worker.tasks).toHaveLength(1);
    expect(f.sessions).toHaveLength(1);
    session.stopGate.resolve();
    await expect.poll(() => f.team.hasActiveWorkers).toBe(false);
  });

  it('keeps the member mailbox available while a Lean delivery check runs', async () => {
    const checking = deferred(),
      finishCheck = deferred();
    const f = fixture({
      beforeVerification: () => {
        checking.resolve();
        return finishCheck.promise;
      },
    });
    try {
      await f.spawn('analyst');
      const worker = f.state.agentTeam!.workers[0]!,
        prior = f.sessions[0]!;
      fs.writeFileSync(
        f.source(worker.worktree),
        fs
          .readFileSync(f.source(worker.worktree), 'utf8')
          .replace('end NativeTeam', 'theorem reusable (n : Nat) : n = n := by rfl\nend NativeTeam'),
      );
      expect(
        await f.tool(
          {
            operation: 'submit',
            summary: 'A useful helper.',
            declarations: [{ file: 'Submission.lean', name: 'NativeTeam.reusable', type: '∀ n : Nat, n = n' }],
          },
          worker.id,
        ),
      ).toMatchObject({ status: 'pending-writer-stop' });
      await prior.complete();
      await checking.promise;
      expect(worker.activity).toBe('checking');
      const target = { caller: ROOT, target: { kind: 'id', threadId: worker.native!.threadId } };
      const send = (mode: 'queueOnly' | 'triggerTurn', text: string) =>
        f.native('send', {
          ...target,
          input: { kind: 'message', mode, message: { kind: 'plaintext', text } },
        });
      const followup = send('triggerTurn', 'Investigate a new gap.');
      const message = send('queueOnly', 'Save this advisory update for later.');
      await expect(followup).rejects.toThrow('math_team_native_member_busy');
      const response = await message;
      expect(f.team.archive.nativeControl!.mailbox).toContainEqual(
        expect.objectContaining({
          id: response.result.submissionId,
          status: 'queued',
        }),
      );
      expect(f.team.archive.deliveries).toHaveLength(0);
      expect(worker.tasks).toHaveLength(1);
      finishCheck.resolve();
      await expect.poll(() => f.team.hasActiveWorkers, { timeout: 30_000 }).toBe(false);
      expect(f.team.archive.deliveries).toHaveLength(1);
      await send('triggerTurn', 'Investigate a new gap.');
      expect(worker.tasks).toHaveLength(2);
    } finally {
      finishCheck.resolve();
    }
  }, 40_000);

  it('answers a followup at once while an idle member integrates checked helpers, then reports readiness to Lead', async () => {
    let gate: ReturnType<typeof deferred> | undefined;
    const waiting = deferred();
    const f = fixture({
      beforeVerification: async () => {
        if (gate) {
          waiting.resolve();
          await gate.promise;
        }
      },
    });
    try {
      await f.spawn('analyst');
      const analyst = f.state.agentTeam!.workers[0]!;
      await f.sessions[0]!.complete();
      await expect.poll(() => f.team.hasActiveWorkers).toBe(false);
      await f.spawn('prover');
      const prover = f.state.agentTeam!.workers[1]!;
      fs.writeFileSync(
        f.source(prover.worktree),
        fs
          .readFileSync(f.source(prover.worktree), 'utf8')
          .replace('end NativeTeam', 'theorem reusable (n : Nat) : n = n := by rfl\nend NativeTeam'),
      );
      expect(
        await f.tool(
          {
            operation: 'submit',
            helpersOnly: true,
            summary: 'A useful helper.',
            declarations: [{ file: 'Submission.lean', name: 'NativeTeam.reusable', type: '∀ n : Nat, n = n' }],
          },
          prover.id,
        ),
      ).toMatchObject({ status: 'pending-writer-stop' });
      await f.sessions[1]!.complete();
      await expect
        .poll(() => f.team.archive.deliveries.some(item => item.kind === 'helpers'), { timeout: 30_000 })
        .toBe(true);
      await expect.poll(() => f.team.hasActiveWorkers, { timeout: 30_000 }).toBe(false);
      gate = deferred();
      const followup = () =>
        f.native('send', {
          caller: ROOT,
          target: { kind: 'id', threadId: analyst.native!.threadId },
          input: {
            kind: 'message',
            mode: 'triggerTurn',
            message: { kind: 'plaintext', text: 'Use the helper for the next step.' },
          },
        });
      // Lead's tool call does not wait for the member's Lean integration.
      await expect(followup()).rejects.toThrow('math_team_native_member_busy');
      await waiting.promise;
      expect(analyst.activity).toBe('integrating');
      expect(analyst.tasks).toHaveLength(1);
      expect(f.sessions).toHaveLength(2);
      await expect(followup()).rejects.toThrow('math_team_native_member_busy');
      gate.resolve();
      await expect
        .poll(
          () =>
            f.team.archive.events.some(
              event =>
                event.to === 'lead' &&
                event.kind === 'message' &&
                event.text.startsWith('analyst finished integrating'),
            ),
          { timeout: 30_000 },
        )
        .toBe(true);
      expect(f.team.archive.adoptions).toContainEqual(
        expect.objectContaining({ targetId: 'analyst', status: 'completed' }),
      );
      await followup();
      expect(analyst.tasks).toHaveLength(2);
      expect(f.sessions).toHaveLength(3);
    } finally {
      gate?.resolve();
    }
  }, 60_000);

  it.each([
    ['standalone helper', true],
    ['proof delivery', false],
  ] as const)(
    'installs a standalone prerequisite before an explicitly queued dependent %s on the first flush',
    async (_kind, helpersOnly) => {
      const f = fixture(),
        leadSource = f.source(f.state.worktree);
      const initialSource = fs.readFileSync(leadSource, 'utf8');
      const prerequisite = 'theorem prerequisite : True := by trivial\n';
      const downstream = 'theorem downstream : True := by exact prerequisite\n';
      const submit = async (agentId: string, name: string, source: string, standalone: boolean) => {
        await f.spawn(agentId, 'Prove and share NativeTeam.' + name + '.');
        const worker = f.team.archive.workers.find(item => item.id === agentId)!;
        const file = f.source(worker.worktree);
        fs.writeFileSync(file, fs.readFileSync(file, 'utf8').replace('theorem original', source + 'theorem original'));
        expect(
          await f.tool(
            {
              operation: 'submit',
              helpersOnly: standalone,
              summary: 'Checked declaration ' + name,
              declarations: [{ file: 'Submission.lean', name: 'NativeTeam.' + name, type: 'True' }],
            },
            agentId,
          ),
        ).toMatchObject({ status: 'pending-writer-stop' });
        await f.sessions.at(-1)!.complete();
        await expect.poll(() => f.team.hasActiveWorkers, { timeout: 30_000 }).toBe(false);
        const reference = f.team.archive.deliveries.find(item => item.agentId === agentId);
        expect(reference).toBeDefined();
        expect(reference!.kind).toBe(standalone ? 'helpers' : undefined);
        return { reference: reference!, evidence: readAgentTeamProofDelivery(reference!.path, f.state) };
      };

      const first = await submit('producer', 'prerequisite', prerequisite, true);
      const second = await submit('consumer', 'downstream', downstream, helpersOnly);
      expect(second.evidence.declarations.map(item => item.name)).toEqual(['NativeTeam.downstream']);
      expect(second.evidence.artifacts[0]!.references?.proof).toContainEqual({
        file: 'Submission.lean',
        name: 'NativeTeam.prerequisite',
      });
      expect(fs.readFileSync(leadSource, 'utf8')).toBe(initialSource);
      expect(await f.tool({ operation: 'adopt', deliveryId: second.reference.id })).toMatchObject({
        ok: true,
        adoption: { targetId: 'lead', status: 'queued' },
      });

      const priorEvents = f.team.archive.events.length;
      await f.team.flushAdoptions();
      const leadEvents = f.team.archive.events.slice(priorEvents).filter(event => event.to === 'lead');
      expect(leadEvents.map(({ kind, deliveryId }) => [kind, deliveryId])).toEqual([
        ['adopted', first.reference.id],
        ['adopted', second.reference.id],
      ]);
      expect(fs.readFileSync(leadSource, 'utf8')).toBe(
        initialSource.replace('theorem original', prerequisite + downstream + 'theorem original'),
      );
    },
    60_000,
  );

  it.each([
    ['standalone helper', true],
    ['proof delivery', false],
  ] as const)(
    'closes a submitted sorry helper with the host tactic battery before the ordinary %s check',
    async (_kind, helpersOnly) => {
      const emitted: Json[] = [];
      const f = fixture({
        emit: (name, payload) => {
          if (name === 'task_tactic_battery') emitted.push(payload);
        },
      });
      await f.spawn('prover', 'Prove and share NativeTeam.shifted.');
      const worker = f.team.archive.workers[0]!,
        file = f.source(worker.worktree);
      fs.writeFileSync(
        file,
        fs
          .readFileSync(file, 'utf8')
          .replace('theorem original', 'theorem shifted (n : Nat) : n + 0 = n := by sorry\ntheorem original'),
      );
      expect(
        await f.tool(
          {
            operation: 'submit',
            helpersOnly,
            summary: 'Helper with an open body.',
            declarations: [{ file: 'Submission.lean', name: 'NativeTeam.shifted', type: '∀ n : Nat, n + 0 = n' }],
          },
          'prover',
        ),
      ).toMatchObject({ status: 'pending-writer-stop' });
      await f.sessions[0]!.complete();
      await expect.poll(() => f.team.hasActiveWorkers, { timeout: 60_000 }).toBe(false);
      expect(emitted).toEqual([
        expect.objectContaining({
          workerId: 'prover',
          declaration: 'NativeTeam.shifted',
          status: 'closed',
          applied: true,
        }),
      ]);
      const source = fs.readFileSync(file, 'utf8');
      expect(source).toContain('theorem shifted (n : Nat) : n + 0 = n := by first |');
      expect(source.match(/sorry/gu)).toHaveLength(1); // only the untouched original statement
      expect(f.team.archive.events).toContainEqual(
        expect.objectContaining({
          to: 'prover',
          kind: 'message',
          text: expect.stringContaining('host tactic battery closed the sorry in NativeTeam.shifted'),
        }),
      );
      const delivery = f.team.archive.deliveries.find(item => item.agentId === 'prover');
      expect(delivery?.kind).toBe(helpersOnly ? 'helpers' : undefined);
      expect(readAgentTeamProofDelivery(delivery!.path, f.state).declarations.map(item => item.name)).toContain(
        'NativeTeam.shifted',
      );
    },
    90_000,
  );

  it('leaves a submitted sorry helper unchanged when the host tactic battery cannot close it', async () => {
    const emitted: Json[] = [];
    const f = fixture({
      emit: (name, payload) => {
        if (name === 'task_tactic_battery') emitted.push(payload);
      },
    });
    await f.spawn('prover', 'Prove and share NativeTeam.wrong.');
    const worker = f.team.archive.workers[0]!,
      file = f.source(worker.worktree);
    fs.writeFileSync(
      file,
      fs
        .readFileSync(file, 'utf8')
        .replace('theorem original', 'theorem wrong (n : Nat) : n = n + 1 := by sorry\ntheorem original'),
    );
    const before = fs.readFileSync(file, 'utf8');
    expect(
      await f.tool(
        {
          operation: 'submit',
          helpersOnly: true,
          summary: 'Helper with an open body.',
          declarations: [{ file: 'Submission.lean', name: 'NativeTeam.wrong', type: '∀ n : Nat, n = n + 1' }],
        },
        'prover',
      ),
    ).toMatchObject({ status: 'pending-writer-stop' });
    await f.sessions[0]!.complete();
    await expect.poll(() => emitted.length, { timeout: 90_000 }).toBe(1);
    expect(emitted[0]).toMatchObject({ declaration: 'NativeTeam.wrong', status: 'failed', applied: false });
    await expect.poll(() => f.team.hasActiveWorkers, { timeout: 60_000 }).toBe(false);
    expect(fs.readFileSync(file, 'utf8')).toBe(before);
    expect(f.team.archive.deliveries.filter(item => item.agentId === 'prover')).toEqual([]);
  }, 150_000);

  it('installs an ordinary prerequisite in an older member before retrying its dependent helper', async () => {
    const f = fixture();
    await f.spawn('consumer');
    await f.sessions[0]!.complete();
    await expect.poll(() => f.team.hasActiveWorkers).toBe(false);
    const consumerSource = f.source(f.team.archive.workers[0]!.worktree);
    const initialSource = fs.readFileSync(consumerSource, 'utf8');

    await f.spawn('producer');
    const producer = f.team.archive.workers[1]!;
    const producerSource = f.source(producer.worktree);
    const prerequisite = 'theorem prerequisite : True := by trivial\n';
    const downstream = 'theorem downstream : True := by exact prerequisite\n';
    const submit = async (name: string, source: string, helpersOnly: boolean) => {
      fs.writeFileSync(
        producerSource,
        fs.readFileSync(producerSource, 'utf8').replace('theorem original', source + 'theorem original'),
      );
      expect(
        await f.tool(
          {
            operation: 'submit',
            helpersOnly,
            summary: 'Publish ' + name,
            declarations: [{ file: 'Submission.lean', name: 'NativeTeam.' + name, type: 'True' }],
          },
          producer.id,
        ),
      ).toMatchObject({ status: 'pending-writer-stop' });
      await f.sessions.at(-1)!.complete();
      await expect.poll(() => f.team.hasActiveWorkers, { timeout: 30_000 }).toBe(false);
      return f.team.archive.deliveries.at(-1)!;
    };
    const first = await submit('prerequisite', prerequisite, false);
    expect(first.kind).toBeUndefined();
    await f.tool({ operation: 'adopt', deliveryId: first.id });
    await f.team.flushAdoptions();
    expect(fs.readFileSync(f.source(f.state.worktree), 'utf8')).toContain(prerequisite);
    await f.native('send', {
      caller: ROOT,
      target: { kind: 'id', threadId: producer.native!.threadId },
      input: {
        kind: 'message',
        mode: 'triggerTurn',
        message: { kind: 'plaintext', text: 'Share the consequence as a standalone helper.' },
      },
    });
    const second = await submit('downstream', downstream, true);
    expect(second.kind).toBe('helpers');
    expect(fs.readFileSync(consumerSource, 'utf8')).toBe(initialSource);

    const priorEvents = f.team.archive.events.length;
    expect(await f.tool({ operation: 'adopt', deliveryId: first.id, targetId: 'consumer' })).toMatchObject({
      ok: true,
    });
    await expect.poll(() => f.team.hasActiveWorkers, { timeout: 30_000 }).toBe(false);
    const events = f.team.archive.events.slice(priorEvents).filter(event => event.deliveryId);
    expect(events.map(({ to, kind, deliveryId }) => [to, kind, deliveryId])).toEqual([
      ['consumer', 'adopted', first.id],
      ['consumer', 'adopted', second.id],
    ]);
    expect(fs.readFileSync(consumerSource, 'utf8')).toBe(
      initialSource.replace('theorem original', prerequisite + downstream + 'theorem original'),
    );
  }, 60_000);

  it('keeps a child accepted by the host when its initiating request is subsequently cancelled', async () => {
    const f = fixture(),
      caller = new AbortController();
    await f.spawn('analyst', undefined, caller.signal);
    caller.abort(new Error('parent-cancelled-after-acceptance'));
    const worker = f.state.agentTeam!.workers[0];
    expect(worker.status).toBe('running');
    expect(worker.tasks[0].cancelRequested).toBeUndefined();
    expect(worker.native!.submissionId).toBe(f.sessions[0].turnId);
    expect(f.team.hasActiveWorkers).toBe(true);
  });

  it('preserves an exact terminal result arriving before the spawn/input acceptance callback', async () => {
    const f = fixture({ earlyCompletion: true });
    const receipt = await f.spawn('analyst');
    expect((receipt.result as Json).agent.status).toEqual({ completed: 'Finished before input receipt.' });
    const native = f.state.agentTeam!.workers[0].native!;
    expect(native.lastOutcome).toEqual({
      turnId: f.sessions[0].turnId,
      status: { completed: 'Finished before input receipt.' },
    });
    expect(native.status).toEqual({ completed: 'Finished before input receipt.' });
    await expect.poll(() => f.team.hasActiveWorkers).toBe(false);
    expect(f.state.agentTeam!.deliveries).toEqual([]);
  });

  it('starts distinct isolated native writers, loads expertise and steers a busy member without a new task', async () => {
    const f = fixture();
    const first = await f.spawn('analyst'),
      second = await f.spawn('engineer', 'Profiles: engineer\nCheck the local source interface.');
    const workers = f.state.agentTeam!.workers;
    expect((first.result as Json).agent.threadId).not.toBe((second.result as Json).agent.threadId);
    expect(workers[0].worktree).not.toBe(workers[1].worktree);
    expect(f.sessions[0].options).toMatchObject({
      isolateProcess: true,
      workspace: workers[0].worktree,
      nativeAgentControl: {
        bootstrap: {
          threadId: workers[0].native!.threadId,
          hostOverrides: {
            cwd: workers[0].worktree,
            workspaceRelocation: { from: f.state.worktree, to: workers[0].worktree },
          },
        },
      },
    });
    expect(f.sessions[0].message).toContain('Investigate a complementary helper.');
    expect(workers[0].native!.runtimeConfiguration).toEqual(f.sessions[0].session.nativeConfiguration);
    expect(workers[0].tasks[0].profileEvidence?.loaded).toEqual(expect.arrayContaining(['D006', 'prover']));
    await f.native('send', {
      caller: ROOT,
      target: { kind: 'id', threadId: workers[0].native!.threadId },
      input: {
        kind: 'message',
        mode: 'triggerTurn',
        message: { kind: 'plaintext', text: 'Consider this advisory observation.' },
      },
      startOptions: {},
    });
    expect(f.sessions).toHaveLength(2);
    expect(workers[0].tasks).toHaveLength(1);
    expect(workers[0].tasks[0].objectiveRevision).toBe(2);
    expect(workers[0].tasks[0].message).toContain('Consider this advisory observation.');
    expect(workers[0].tasks[0].profileEvidence?.loaded).toEqual(expect.arrayContaining(['D006', 'prover']));
    expect(workers[0].tasks[0].objectiveHistory?.[0]?.revision).toBe(1);
    expect(f.sessions[0].inputs).toMatchObject([{ author: '/root', threadId: workers[0].native!.threadId }]);
    expect(f.sessions[0].inputs[0]).not.toHaveProperty('contextItems');
    expect(
      await f.tool({ operation: 'spawn', agentId: 'shadow', message: 'Attempt an obsolete transport.' }),
    ).toMatchObject({ ok: false });
  });

  it('delivers the new specialty in the attributed busy input and records it only after acceptance', async () => {
    const f = fixture();
    await f.spawn('analyst');
    const worker = f.state.agentTeam!.workers[0],
      task = worker.tasks[0],
      session = f.sessions[0];
    const cards = [
      {
        assetId: 'ideal',
        name: 'User expert on ideals',
        version: '1',
        digest: 'b'.repeat(64),
        summary: 'Fractional ideals',
        knowledge: 'Observe the hypotheses of the chosen factorization law.',
      },
    ];
    f.state.researchDelegation = {
      mode: 'team',
      maxAgents: 3,
      personalExperts: { cards, digest: personalExpertCardsDigest(cards) },
    };
    const text = 'Profiles: D012, engineer, asset:ideal\nCheck the ideal factorization interface.';
    const input = { kind: 'message', mode: 'triggerTurn', message: { kind: 'encrypted', text } };
    const startOptions = { initiatingAgentPath: '/root', parentTurnId: 'root-followup' };
    const send = () =>
      f.native('send', {
        caller: ROOT,
        target: { kind: 'id', threadId: worker.native!.threadId },
        input,
        startOptions,
      });
    vi.mocked(session.session.nativeAgentControl!.input).mockResolvedValueOnce({ accepted: false });
    await expect(send()).rejects.toThrow('math_team_native_input_not_accepted');
    expect(task.objectiveRevision).toBe(1);
    expect(task.profileEvidence?.loaded).toEqual(['D006', 'prover']);
    await send();
    expect(f.sessions).toHaveLength(1);
    expect(session.inputs[0]).toMatchObject({ author: '/root', input, startOptions, expectedTurnId: session.turnId });
    const passage = session.inputs[0].contextItems[0].content[0].text;
    expect(passage).toContain('The ideal class group measures the obstruction to principality');
    expect(passage).toContain(
      path.join(path.dirname(session.options.skills![0].path), 'references/domain-materials/number-theory.md'),
    );
    expect(passage).toContain('Profile engineer');
    expect(passage).toContain(cards[0].knowledge);
    expect(task.message).toBe(text);
    expect(task.profileEvidence?.loaded).toEqual(['D012', 'engineer', 'asset:ideal']);
    expect(task.profileEvidence?.sources.find(source => source.kind === 'collected-reading')?.loading).toBe(
      'available-on-demand',
    );
    await send();
    expect(session.inputs[1]).not.toHaveProperty('contextItems');
  });

  it('resumes a yielded draft in the same task with the latest native instruction', async () => {
    const f = fixture();
    await f.spawn('analyst');
    const worker = f.state.agentTeam!.workers[0],
      task = worker.tasks[0],
      first = f.sessions[0];
    fs.writeFileSync(path.join(worker.worktree, 'RESEARCH.md'), 'A saved dependency question.\n');
    expect(await f.tool({ operation: 'yield', reason: 'Need a checked dependency.' }, worker.id)).toMatchObject({
      status: 'pending-writer-stop',
    });
    await first.complete();
    await expect.poll(() => f.team.hasActiveWorkers).toBe(false);
    expect(task.status).toBe('paused');
    const oldInput = worker.native!.initialInput;
    await expect(
      f.native('send', {
        caller: ROOT,
        target: { kind: 'id', threadId: worker.native!.threadId },
        input: {
          kind: 'message',
          mode: 'triggerTurn',
          message: { kind: 'plaintext', text: 'Profiles: unknown-profile\nContinue the draft.' },
        },
        startOptions: {},
      }),
    ).rejects.toThrow('math_team_profile_unresolved');
    expect(worker.native!.initialInput).toEqual(oldInput);
    expect(task.status).toBe('paused');
    expect(task.objectiveRevision).toBe(1);
    expect(f.sessions).toHaveLength(1);
    await f.native('send', {
      caller: ROOT,
      target: { kind: 'id', threadId: worker.native!.threadId },
      input: {
        kind: 'message',
        mode: 'triggerTurn',
        message: { kind: 'plaintext', text: 'The dependency is now available; continue.' },
      },
      startOptions: { parentTurnId: 'root-turn-2' },
    });
    expect(worker.tasks).toHaveLength(1);
    expect(worker.tasks[0]).toBe(task);
    expect(task.objectiveRevision).toBe(2);
    expect(task.message).toContain('The dependency is now available; continue.');
    expect(task.profileEvidence?.loaded).toEqual(expect.arrayContaining(['D006', 'prover']));
    expect(task.objectiveHistory?.[0]?.message).toContain('Investigate a complementary helper.');
    expect(f.sessions).toHaveLength(2);
    expect(f.sessions[1].session.threadId).toBe(first.session.threadId);
    expect(f.sessions[1].options.nativeAgentControl!.initialInput).toMatchObject({
      author: '/root',
      input: { message: { text: 'The dependency is now available; continue.' } },
    });
    expect(fs.readFileSync(path.join(worker.worktree, 'RESEARCH.md'), 'utf8')).toContain('saved dependency');
  });

  it('keeps an unchanged handoff paused and accepts new instructions on the same draft', async () => {
    const f = fixture();
    const objective = 'Prove the same helper.';
    await f.spawn('analyst', 'Profiles: prover\n' + objective);
    const worker = f.state.agentTeam!.workers[0],
      task = worker.tasks[0],
      first = f.sessions[0];
    expect(await f.tool({ operation: 'yield', reason: 'Waiting for a checked premise.' }, worker.id)).toMatchObject({
      status: 'pending-writer-stop',
    });
    await first.complete();
    await expect.poll(() => f.team.hasActiveWorkers).toBe(false);
    expect(task.status).toBe('paused');
    const saved = readSolverRunState(path.join(f.directory, 'state.json')).agentTeam!.workers[0]!.tasks[0]!;
    expect(saved.sourceCommit).toBe(saved.lastStartedSourceCommit);
    const followup = (text: string) =>
      f.native('send', {
        caller: ROOT,
        target: { kind: 'id', threadId: worker.native!.threadId },
        input: { kind: 'message', mode: 'triggerTurn', message: { kind: 'plaintext', text } },
      });
    await expect(followup(objective)).rejects.toThrow('math_team_native_followup_unchanged');
    expect(f.sessions).toHaveLength(1);
    expect(task).toMatchObject({ status: 'paused', objectiveRevision: 1 });
    await followup('First derive the premise by induction.');
    expect(worker.tasks).toEqual([task]);
    expect(task).toMatchObject({ status: 'running', objectiveRevision: 2 });
  });

  it('can reuse a yielded worker for a different route and return to its original task', async () => {
    const f = fixture();
    await f.spawn('analyst', 'Route: initial\nProfiles: prover, D006\nInvestigate the first approach.');
    const worker = f.state.agentTeam!.workers[0],
      original = worker.tasks[0];
    expect(original).toMatchObject({ routeId: 'initial', profileEvidence: { selected: ['prover', 'D006'] } });
    expect(await f.tool({ operation: 'yield', reason: 'Awaiting a dependency.' }, worker.id)).toMatchObject({
      status: 'pending-writer-stop',
    });
    await f.sessions[0].complete();
    await expect.poll(() => f.team.hasActiveWorkers).toBe(false);
    const followup = (text: string) =>
      f.native('send', {
        caller: ROOT,
        target: { kind: 'id', threadId: worker.native!.threadId },
        input: { kind: 'message', mode: 'triggerTurn', message: { kind: 'plaintext', text } },
      });
    await followup('Route: other\nProfiles: engineer\nCheck an independent approach while the first waits.');
    expect(worker.tasks).toHaveLength(2);
    expect(original.status).toBe('paused');
    expect(worker.tasks[1]).toMatchObject({
      routeId: 'other',
      status: 'running',
      profileEvidence: { selected: ['engineer'] },
    });
    expect(f.sessions[1].message).toContain('Check an independent approach');
    await f.sessions[1].complete();
    await expect.poll(() => f.team.hasActiveWorkers).toBe(false);
    await followup('Route: initial\nThe dependency is ready. Continue the original approach.');
    expect(worker.tasks).toHaveLength(2);
    expect(original).toMatchObject({ status: 'running', objectiveRevision: 2 });
    expect(f.sessions[2].message).toContain('Continue the original approach');
  });

  it('releases an interrupted route for a replacement, retaining the stopped draft', async () => {
    const f = fixture();
    await f.spawn('analyst', 'Route: obsolete\nInvestigate the initial route.');
    const worker = f.team.archive.workers[0],
      task = worker.tasks[0];
    fs.writeFileSync(path.join(worker.worktree, 'RESEARCH.md'), 'Partial result.\n');
    await f.native('interrupt', {
      caller: ROOT,
      target: { kind: 'id', threadId: worker.native!.threadId },
      version: 'v2',
    });
    await expect.poll(() => f.team.hasActiveWorkers).toBe(false);
    expect(task.status).toBe('interrupted');
    const commit = task.sourceCommit;
    await f.spawn('peer');
    await expect(
      f.tool({ operation: 'retire_route', routeId: 'obsolete', reason: 'Refuted by the saved probe.' }),
    ).resolves.toMatchObject({ cancelledTaskIds: [task.id], releasedAgentIds: [worker.id] });
    await f.spawn('replacement');
    expect(task).toMatchObject({ status: 'cancelled', sourceCommit: commit });
    expect(fs.readFileSync(path.join(worker.worktree, 'RESEARCH.md'), 'utf8')).toBe('Partial result.\n');
  });

  it('keeps another interrupted route resumable when retiring a paused route', async () => {
    const f = fixture();
    await f.spawn('analyst', 'Route: keep\nInvestigate this route.');
    const worker = f.team.archive.workers[0],
      target = { kind: 'id', threadId: worker.native!.threadId };
    await f.native('interrupt', { caller: ROOT, target, version: 'v2' });
    await expect.poll(() => f.team.hasActiveWorkers).toBe(false);
    const followup = (text: string) =>
      f.native('send', {
        caller: ROOT,
        target,
        input: {
          kind: 'message',
          mode: 'triggerTurn',
          message: { kind: 'plaintext', text },
        },
      });
    await followup('Route: obsolete\nExplore another approach.');
    await f.tool({ operation: 'yield', reason: 'Awaiting evidence.' }, worker.id);
    await f.sessions[1].complete();
    await expect.poll(() => f.team.hasActiveWorkers).toBe(false);
    expect(await f.tool({ operation: 'retire_route', routeId: 'obsolete', reason: 'No longer needed.' })).toMatchObject(
      { releasedAgentIds: [] },
    );
    await followup('Continue the remaining approach.');
    expect(worker.tasks.map(task => [task.routeId, task.status])).toEqual([
      ['keep', 'running'],
      ['obsolete', 'cancelled'],
    ]);
  });

  it('releases a slot left on a retired interrupted assignment by an older checkpoint', async () => {
    const f = fixture();
    await f.spawn('analyst', 'Route: obsolete\nInvestigate this route.');
    const worker = f.team.archive.workers[0];
    await f.native('interrupt', {
      caller: ROOT,
      target: { kind: 'id', threadId: worker.native!.threadId },
      version: 'v2',
    });
    await expect.poll(() => f.team.hasActiveWorkers).toBe(false);
    f.team.archive.retiredRoutes = [{ routeId: 'obsolete', retiredAt: Date.now(), reason: 'Refuted.', source: 'lead' }];
    await f.team.restore();
    expect(worker.status).toBe('stopped');
    expect(worker.tasks[0]).toMatchObject({ status: 'cancelled', cancelRequested: { reason: 'Refuted.' } });
    await f.spawn('peer');
    await f.spawn('replacement');
  });

  it('dispatches the next preview page without acknowledging a truncated body', async () => {
    const f = fixture();
    await f.spawn('analyst');
    await f.sessions[0].complete();
    await expect.poll(() => f.team.hasActiveWorkers).toBe(false);
    const team = f.team.archive,
      worker = team.workers[0],
      seq = team.events.at(-1)?.sequence ?? 0;
    for (let i = 1; i <= 9; i++)
      team.events.push({
        sequence: seq + i,
        at: Date.now(),
        from: 'lead',
        to: worker.id,
        kind: 'message',
        text: i === 1 ? 'A'.repeat(801) : 'fixed-notice-' + i,
      });
    for (let turn = 1; turn <= 2; turn++) {
      await f.native('send', {
        caller: ROOT,
        target: { kind: 'id', threadId: worker.native!.threadId },
        input: {
          kind: 'message',
          mode: 'triggerTurn',
          message: { kind: 'plaintext', text: 'Check step ' + turn },
        },
      });
      const message = f.sessions[turn].message;
      expect(message).toContain(turn === 1 ? 'fixed-notice-8' : 'fixed-notice-9');
      expect(message).not.toContain(turn === 1 ? 'fixed-notice-9' : 'fixed-notice-8');
      const saved = readSolverRunState(path.join(f.directory, 'state.json')).agentTeam!.workers[0];
      expect(saved.previewCursor).toBeGreaterThanOrEqual(seq + (turn === 1 ? 8 : 9));
      expect(saved.cursor).toBeLessThan(seq + 1);
      await f.sessions[turn].complete();
      await expect.poll(() => f.team.hasActiveWorkers).toBe(false);
    }
  });

  it('holds legacy queued routes for reassignment when the checkpoint has only one native input', async () => {
    const f = fixture();
    await f.spawn('analyst', 'Route: initial\nInvestigate the first approach.');
    const worker = f.state.agentTeam!.workers[0];
    await f.sessions[0].complete();
    await expect.poll(() => f.team.hasActiveWorkers).toBe(false);
    const earlier = {
      id: 'queued-earlier',
      message: 'First queued approach.',
      status: 'queued' as const,
      routeId: 'earlier',
    };
    const latest = {
      id: 'queued-latest',
      message: 'Last queued approach.',
      status: 'queued' as const,
      routeId: 'latest',
    };
    worker.tasks.push(earlier, latest);
    worker.native!.initialInput = {
      author: '/root',
      input: {
        kind: 'message',
        mode: 'triggerTurn',
        message: { kind: 'plaintext', text: 'Route: latest\nLast queued approach.' },
      },
    };
    await f.team.restore();
    expect(worker.tasks.slice(-2).map(task => task.status)).toEqual(['interrupted', 'interrupted']);
    expect(f.team.hasActiveWorkers).toBe(false);
    expect(f.sessions).toHaveLength(1);
    await f.native('send', {
      caller: ROOT,
      target: { kind: 'id', threadId: worker.native!.threadId },
      input: {
        kind: 'message',
        mode: 'triggerTurn',
        message: { kind: 'plaintext', text: 'Route: earlier\nContinue the saved earlier approach.' },
      },
    });
    expect(worker.tasks.find(task => task.id === earlier.id)?.status).toBe('running');
    expect(f.sessions[1].message).toContain('Continue the saved earlier approach');
  });

  it('returns the pre-interruption observation and retains the member, task and draft for continuation', async () => {
    const f = fixture();
    await f.spawn('analyst');
    const worker = f.state.agentTeam!.workers[0],
      task = worker.tasks[0];
    fs.writeFileSync(path.join(worker.worktree, 'RESEARCH.md'), 'Retain this partial argument.\n');
    const snapshot = await f.native('interrupt', {
      caller: ROOT,
      target: { kind: 'id', threadId: worker.native!.threadId },
      version: 'v2',
    });
    expect(snapshot.result).toMatchObject({ kind: 'loaded', agent: { status: 'running' } });
    await expect.poll(() => f.team.hasActiveWorkers).toBe(false);
    expect(worker.status).toBe('interrupted');
    expect(task.status).toBe('interrupted');
    expect(worker.native!.status).toBe('shutdown');
    expect(worker.native!.agent!.status).toBe('shutdown');
    expect(worker.native!.writerStop).toMatchObject({ source: 'writer-stop', turnId: f.sessions[0].turnId });
    expect(worker.native!.lastOutcome).toBeUndefined();
    const saved = readSolverRunState(path.join(f.directory, 'state.json')).agentTeam!.workers[0].native!;
    expect(saved.status).toBe('shutdown');
    expect(saved.lastOutcome).toBeUndefined();
    await f.native('send', {
      caller: ROOT,
      target: { kind: 'id', threadId: worker.native!.threadId },
      input: { kind: 'message', mode: 'triggerTurn', message: { kind: 'plaintext', text: 'Continue the saved task.' } },
      startOptions: {},
    });
    expect(worker.tasks).toHaveLength(1);
    expect(worker.tasks[0]).toBe(task);
    expect(f.sessions[1].session.threadId).toBe(f.sessions[0].session.threadId);
    expect(fs.readFileSync(path.join(worker.worktree, 'RESEARCH.md'), 'utf8')).toContain('partial argument');
    // Native admission cannot create a second model turn beside the dispatched writer.
    await expect(
      f.sessions[1].native('admitTurn', { threadId: worker.native!.threadId, turnId: 'unexpected-second-turn' }),
    ).rejects.toThrow('native_turn_not_dispatched');
  });

  it('does not publish completed native research as proof and waits for writer shutdown before checking a nomination', async () => {
    const f = fixture();
    await f.spawn('analyst');
    const worker = f.state.agentTeam!.workers[0];
    await f.sessions[0].complete();
    await expect.poll(() => f.team.hasActiveWorkers).toBe(false);
    expect(f.state.agentTeam!.deliveries).toHaveLength(0);
    expect(worker.tasks[0].researchArtifactId).toBeTruthy();
    await f.native('send', {
      caller: ROOT,
      target: { kind: 'id', threadId: worker.native!.threadId },
      input: {
        kind: 'message',
        mode: 'triggerTurn',
        message: { kind: 'plaintext', text: 'Profiles: prover\nSave and submit the helper.' },
      },
      startOptions: {},
    });
    expect(worker.tasks).toHaveLength(2);
    await f.native('send', {
      caller: ROOT,
      target: { kind: 'id', threadId: worker.native!.threadId },
      input: {
        kind: 'message',
        mode: 'triggerTurn',
        message: {
          kind: 'plaintext',
          text: 'Profiles: engineer, prover\nCheck this helper against the owned source interface.',
        },
      },
      startOptions: {},
    });
    expect(worker.tasks).toHaveLength(2);
    expect(worker.tasks[1].objectiveRevision).toBe(2);
    expect(worker.tasks[1].profileEvidence?.loaded).toEqual(['engineer', 'prover']);
    const draft = fs
      .readFileSync(f.source(worker.worktree), 'utf8')
      .replace('end NativeTeam', 'theorem reusable (n : Nat) : n = n := by rfl\nend NativeTeam');
    fs.writeFileSync(f.source(worker.worktree), draft);
    expect(
      await f.tool(
        {
          operation: 'submit',
          summary: 'A useful helper.',
          declarations: [{ file: 'Submission.lean', name: 'NativeTeam.reusable', type: '∀ n : Nat, n = n' }],
        },
        worker.id,
      ),
    ).toMatchObject({ status: 'pending-writer-stop' });
    const second = f.sessions[1];
    await second.complete(false);
    expect(f.state.agentTeam!.deliveries).toHaveLength(0);
    second.stopGate.resolve();
    await expect.poll(() => f.team.hasActiveWorkers, { timeout: 60_000 }).toBe(false);
    expect(worker.writerStopUnconfirmed).toBeUndefined();
    expect(f.state.agentTeam!.deliveries).toHaveLength(1);
    expect(worker.tasks[1].deliveryId).toBe(f.state.agentTeam!.deliveries[0].id);
    expect(f.state.agentTeam!.events.find(event => event.kind === 'delivery')).toMatchObject({
      deliveryId: worker.tasks[1].deliveryId,
      text: expect.stringContaining('Lean signature: NativeTeam.reusable (n : Nat) : n = n'),
    });
    expect(f.state.phase).toBe('running');
  }, 70_000);

  it('pins a submitted declaration across an in-flight reassignment and an interruption before completion', async () => {
    const f = fixture(),
      inspected = {
        deliveryId: 'a'.repeat(64),
        taskId: 'draft',
        agentId: 'producer',
        commit: f.state.problem.baseCommit,
        kind: 'inspected' as const,
        at: '2026-01-01',
      };
    const alsoInspected = { ...inspected, deliveryId: 'b'.repeat(64) },
      adopted = { ...alsoInspected, kind: 'adopted' as const };
    f.team.archive.leadExposures = [inspected, alsoInspected, adopted];
    await f.spawn('analyst', 'Prove helper A.', undefined, 'plaintext', { Forked: [] });
    f.team.archive.leadExposures.push({ ...inspected, deliveryId: 'c'.repeat(64) });
    const worker = f.state.agentTeam!.workers[0]!,
      task = worker.tasks[0]!,
      session = f.sessions[0]!;
    const address = { caller: ROOT, target: { kind: 'id', threadId: worker.native!.threadId } };
    const followup = () =>
      f.native('send', {
        ...address,
        input: {
          kind: 'message',
          mode: 'triggerTurn',
          message: { kind: 'plaintext', text: 'Investigate a new question B.' },
        },
        startOptions: {},
      });
    const steering = deferred();
    const acknowledge = deferred();
    vi.mocked(session.session.nativeAgentControl!.input).mockImplementationOnce(async () => {
      steering.resolve();
      await acknowledge.promise;
      return { accepted: true, threadId: worker.native!.threadId, submissionId: session.turnId };
    });
    const inFlight = followup();
    await steering.promise;
    fs.writeFileSync(
      f.source(worker.worktree),
      fs
        .readFileSync(f.source(worker.worktree), 'utf8')
        .replace('end NativeTeam', 'theorem helperA : True := by trivial\nend NativeTeam'),
    );
    const nomination = {
      operation: 'submit',
      summary: 'A is ready.',
      declarations: [{ file: 'Submission.lean', name: 'NativeTeam.helperA', type: 'True' }],
    };
    expect(await f.tool(nomination, worker.id)).toMatchObject({ status: 'pending-writer-stop' });
    acknowledge.resolve();
    await inFlight;
    expect(task.objectiveRevision).toBe(2);
    expect(
      readSolverRunState(path.join(f.directory, 'state.json')).agentTeam!.workers[0]!.tasks[0]!.nomination,
    ).toMatchObject({ objectiveRevision: 1, objectiveDigest: mathDigest('Prove helper A.') });
    await expect(followup()).rejects.toThrow('math_team_submission_pending');
    expect(
      await f.tool(
        {
          ...nomination,
          summary: 'Replace A.',
          declarations: [{ file: 'Submission.lean', name: 'NativeTeam.other', type: 'False' }],
        },
        worker.id,
      ),
    ).toMatchObject({ ok: false });
    expect(f.team.archive.deliveries).toHaveLength(0);
    await f.native('interrupt', { ...address, version: 'v2' });
    await expect.poll(() => f.team.hasActiveWorkers, { timeout: 60_000 }).toBe(false);
    expect(task.status).toBe('interrupted');
    expect(f.team.archive.deliveries).toHaveLength(1);
    const delivery = readAgentTeamProofDelivery(f.team.archive.deliveries[0]!.path, f.state);
    expect(delivery.provenance).toMatchObject({
      taskId: task.id,
      objectiveRevision: 1,
      objectiveDigest: mathDigest('Prove helper A.'),
    });
    expect(delivery.provenance?.spawnHistory).toBe('parent-history');
    expect(delivery.provenance?.exposures).toEqual([{ ...inspected, kind: 'possible-via-parent' }, adopted]);
    const durable = readSolverRunState(path.join(f.directory, 'state.json'));
    expect(agentTeamOverview(durable).workers[0]?.deliveryExposures).toEqual(delivery.provenance!.exposures);
    expect(delivery.declarations).toEqual(nomination.declarations);
    await followup();
    expect(worker.tasks).toHaveLength(2);
    expect(task.deliveryId).toBe(delivery.id);
    expect(task.objectiveRevision).toBe(2);
  }, 70_000);
});
