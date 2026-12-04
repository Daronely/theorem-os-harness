import { afterEach, describe, expect, it, vi } from 'vitest';
import { WebJobs } from '../apps/web/jobs';
import { decodeTaskDraft } from '../apps/web/client/draft';
import type { WebRunner } from '../apps/web/runner';
import type { WebObservation } from '../apps/web/collaboration';
import {
  webLimits,
  type WebProvider,
  type WebResult,
  type WebRunInput,
  type WorkerInput,
  type WorkerMessage,
} from '../apps/web/shared';
import { mathDigest } from '../src/math/mathRuntimeIo';
import { buildTheoremKnowledge, type KnowledgeCandidate } from '../src/solver/theoremKnowledge';
import { mailsCompletion } from '../apps/web/completionMail';
import { webAgentTeamPreset } from '../apps/web/researchMode';

const provider: WebProvider = { id: 'openai', name: 'OpenAI', baseUrl: 'https://api.openai.com/v1' };
const input = (apiKey = 'sk-test-job-secret'): WebRunInput => ({
  providerId: provider.id,
  apiKey,
  model: 'gpt-6.1-sol',
  effort: 'xhigh',
  source: 'theorem example : True := by sorry',
  task: 'Prove the theorem',
  maxTurns: 2,
  maxRunSeconds: 30,
  workers: 1,
  coordination: 'cooperative',
});
const known = (name: string): KnowledgeCandidate => ({
  name: `Saved.${name}`,
  file: 'Submission.lean',
  type: 'True',
  typeKind: 'closed-task-type',
  kind: 'lemma',
  description: name,
  premises: [],
  dependencies: { statement: [], proof: [], tasks: [], coverage: 'recorded' },
  files: { 'Submission.lean': `namespace Saved\nlemma ${name} : True := by trivial\nend Saved\n` },
  provenance: {
    kind: 'solver-check',
    problemId: 'fixture',
    source: 'saved/state.json',
    sourceDigest: mathDigest(name),
    receiptIds: [name],
  },
});
const result = (proof = 'theorem example : True := by trivial'): WebResult => ({
  status: 'evaluated_passed',
  proof,
  report: { acceptance: 'kernel_verified' },
});
const tick = () => new Promise<void>(resolve => setImmediate(resolve));
const observation = (webRunId: string, solverRunId: string, sequence: number): WebObservation => {
  const snapshot = {
    schema: 'theoremos.run-observation.v1',
    runId: solverRunId,
    stateDigest: mathDigest(`${solverRunId}:${sequence}`),
    resultDigest: null,
  };
  return {
    schema: 'theorem-os.web-observation.v1',
    webRunId,
    solverRunId,
    sequence,
    observedAt: new Date(1_800_000_000_000 + sequence).toISOString(),
    evidence: 'recorded-not-replayed',
    acceptance: 'not-assessed',
    snapshot,
    inspection: {
      runId: solverRunId,
      snapshot,
      tasks: [],
      workers: [],
      edits: [],
    } as unknown as WebObservation['inspection'],
    plan: null,
    sources: [],
    checks: [],
    guidance: [],
    coverage: { sources: 'recorded', checks: 'recorded' },
  };
};

type Call = {
  input: WorkerInput;
  signal: AbortSignal;
  send(message: WorkerMessage): void;
  finish(value?: WebResult): void;
  end(): void;
  fail(error: Error): void;
};
class ControlledRunner implements WebRunner {
  calls: Call[] = [];
  active = 0;
  peak = 0;
  async readiness() {
    return { ready: true, message: 'Test worker ready' };
  }
  async run(value: WorkerInput, send: (message: WorkerMessage) => void, signal: AbortSignal) {
    this.active++;
    this.peak = Math.max(this.peak, this.active);
    try {
      await new Promise<void>((resolve, reject) => {
        const abort = () => reject(new Error('Worker aborted'));
        const finish = (value = result()) => {
          send({ type: 'result', result: value });
          resolve();
        };
        this.calls.push({ input: value, signal, send, finish, end: resolve, fail: reject });
        signal.addEventListener('abort', abort, { once: true });
        if (signal.aborted) abort();
      });
    } finally {
      this.active--;
    }
  }
}

describe('web job ownership, scheduling and secret lifetime without provider calls', () => {
  const queues: WebJobs[] = [];
  const setup = (concurrency = 1, queueLimit = 8) => {
    const runner = new ControlledRunner();
    const jobs = new WebJobs(runner, { concurrency, queueLimit });
    queues.push(jobs);
    return { runner, jobs };
  };
  afterEach(async () => {
    await Promise.all(queues.splice(0).map(jobs => jobs.close()));
  });

  it.each(['proof-first', 'review-first'] as const)(
    'notifies completion once after both proof and statement approval (%s)',
    async order => {
      const runner = new ControlledRunner(),
        accepted = vi.fn(),
        mailed: string[] = [];
      const jobs = new WebJobs(
        runner,
        { concurrency: 1, queueLimit: 8 },
        {
          onAccepted: accepted,
          onFinished: (_owner, run) => {
            if (mailsCompletion(run)) mailed.push(run.id);
          },
        },
      );
      queues.push(jobs);
      const original = input(),
        run = jobs.create('owner', original, provider, undefined, undefined, {
          compiled: { fixture: true },
          provenance: {
            id: 'formalization',
            original: 'Original problem',
            candidateDigest: 'candidate',
            confirmation: 'pending',
          },
        });
      const approved = {
        evidenceSha256: 'a'.repeat(64),
        confirmedAt: new Date().toISOString(),
        sourceSha256: mathDigest(run.source),
        environment: run.environment,
      };
      await tick();
      if (order === 'proof-first') {
        runner.calls[0].finish();
        await tick();
        expect(run.result?.status).toBe('evaluated_passed');
        expect(accepted).not.toHaveBeenCalled();
        expect(mailed).toEqual([]);
      }
      jobs.reviewFormalization('owner', run.id, 'candidate', 'automatic', approved);
      if (order === 'review-first') {
        expect(accepted).not.toHaveBeenCalled();
        expect(mailed).toEqual([]);
        runner.calls[0].finish();
        await tick();
      }
      jobs.reviewFormalization('owner', run.id, 'candidate', 'automatic', approved);
      expect(accepted).toHaveBeenCalledExactlyOnceWith('owner');
      expect(mailed).toEqual([run.id]);
      expect(run.status).toBe('completed');
      expect(run.result?.status).toBe('evaluated_passed');
      expect(runner.calls).toHaveLength(1);
      expect(runner.calls[0].input.formalization).toBeUndefined();
      expect(runner.calls[0].input.input.task).toBe(original.task);
    },
  );

  it('keeps an independently accepted proof when its meaning is rejected and ignores updates for other identities', async () => {
    const { jobs, runner } = setup();
    const run = jobs.create('owner', input(), provider, undefined, undefined, {
      compiled: { fixture: true },
      provenance: {
        id: 'formalization',
        original: 'Original problem',
        candidateDigest: 'candidate',
        confirmation: 'pending',
      },
    });
    await tick();
    runner.calls[0].finish();
    await tick();
    jobs.reviewFormalization('another-owner', run.id, 'candidate', 'rejected');
    jobs.reviewFormalization('owner', run.id, 'different-candidate', 'rejected');
    expect(run.formalization?.confirmation).toBe('pending');
    const proof = run.result?.proof;
    jobs.reviewFormalization('owner', run.id, 'candidate', 'rejected');
    jobs.reviewFormalization('owner', run.id, 'candidate', 'interrupted');
    expect(run).toMatchObject({
      status: 'completed',
      result: { status: 'evaluated_passed', proof },
      formalization: { confirmation: 'rejected' },
    });
    expect(mailsCompletion(run)).toBe(false);
    expect(run.formalization?.evidenceSha256).toBeUndefined();
  });

  it('accepts only host-declared solver transitions and preserves observation history without granting acceptance', async () => {
    const { jobs, runner } = setup(),
      run = jobs.create('owner', input(), provider);
    await tick();
    const send = runner.calls[0].send;
    send({ type: 'observation', observation: observation(run.id, 'solver-first', 1) });
    send({ type: 'observation', observation: observation(run.id, 'solver-next', 2) });
    expect(run.observation?.solverRunId).toBe('solver-first');
    // Runs saved before solverAttempt existed must retain the same identity guard.
    delete run.solverAttempt;
    for (const message of [
      { previousSolverRunId: 'unrelated-solver', solverRunId: 'solver-next', round: 1 },
      { previousSolverRunId: 'solver-first', solverRunId: 'solver-first', round: 1 },
      { previousSolverRunId: 'solver-first', solverRunId: 'solver-next', round: 0 },
    ])
      send({ type: 'library_restart', ...message });
    expect(run.observation?.solverRunId).toBe('solver-first');

    send({ type: 'library_restart', previousSolverRunId: 'solver-first', solverRunId: 'solver-next', round: 1 });
    expect(run.solverAttempt).toEqual({ solverRunId: 'solver-next', round: 1, sequence: 1 });
    expect(run.observation).toBeUndefined();
    expect(run.status).toBe('running');
    expect(run.result).toBeUndefined();
    for (const candidate of [
      observation(run.id, 'solver-first', 2),
      observation(run.id, 'unrelated-solver', 2),
      observation(run.id, 'solver-next', 1),
    ])
      send({ type: 'observation', observation: candidate });
    expect(run.observation).toBeUndefined();
    send({ type: 'observation', observation: observation(run.id, 'solver-next', 2) });
    expect(run.observation).toMatchObject({ solverRunId: 'solver-next', sequence: 2, acceptance: 'not-assessed' });
    send({ type: 'library_restart', previousSolverRunId: 'solver-next', solverRunId: 'solver-third', round: 1 });
    expect(run.observation?.solverRunId).toBe('solver-next');
    send({ type: 'library_restart', previousSolverRunId: 'solver-next', solverRunId: 'solver-third', round: 2 });
    send({ type: 'observation', observation: observation(run.id, 'solver-third', 3) });
    expect(run.solverAttempt).toEqual({ solverRunId: 'solver-third', round: 2, sequence: 3 });
    expect(jobs.storage.listObservations('owner', run.id).map(item => [item.solverRunId, item.sequence])).toEqual([
      ['solver-first', 1],
      ['solver-next', 2],
      ['solver-third', 3],
    ]);
    expect(run.result).toBeUndefined();
    runner.calls[0].finish({ status: 'incomplete', proof: '', report: {} });
    await tick();
  });

  it('binds the first observed solver directly when an earlier library round had no observation', async () => {
    const { jobs, runner } = setup(),
      run = jobs.create('owner', input(), provider);
    await tick();
    const send = runner.calls[0].send;
    const artifact = {
      source: 'theorem example : True := by trivial',
      workerId: 'solver',
      capturedAt: new Date().toISOString(),
      status: 'candidate' as const,
    };
    send({ type: 'artifact', artifact });
    expect(run.artifact).toEqual(artifact);
    send({ type: 'progress', event: 'library_continuation_started', message: 'Library installed' });
    expect(run.artifact).toBeUndefined();
    send({ type: 'library_restart', previousSolverRunId: 'unobserved-solver', solverRunId: 'solver-next', round: 1 });
    expect(run.solverAttempt).toBeUndefined();
    send({ type: 'observation', observation: observation(run.id, 'solver-next', 1) });
    expect(run.solverAttempt).toEqual({ solverRunId: 'solver-next', round: 0, sequence: 1 });
    send({ type: 'library_restart', previousSolverRunId: 'solver-next', solverRunId: 'solver-third', round: 2 });
    send({ type: 'observation', observation: observation(run.id, 'solver-third', 2) });
    expect(run.solverAttempt).toEqual({ solverRunId: 'solver-third', round: 2, sequence: 2 });
    expect(run.status).toBe('running');
    expect(run.result).toBeUndefined();
    runner.calls[0].finish({ status: 'incomplete', proof: '', report: {} });
    await tick();
  });

  it('keeps the original native route approval and its receipt after installing a library', async () => {
    const { jobs, runner } = setup(),
      run = jobs.create('owner', { ...input(), ...webAgentTeamPreset(3), planApproval: true }, provider);
    await tick();
    const send = runner.calls[0].send;
    const nativeObservation = (solverRunId: string, sequence: number) => {
      const snapshot = observation(run.id, solverRunId, sequence);
      snapshot.inspection.configuration = {
        researchMode: 'skill',
        researchSkill: { name: 'fixture', digest: mathDigest('fixture'), loading: 'native' },
        researchDelegation: { mode: 'team', maxAgents: 3 },
      } as WebObservation['inspection']['configuration'];
      return snapshot;
    };
    const initial = nativeObservation('solver-first', 1),
      planVersion = 'original-plan',
      id = 'approved-plan';
    initial.inspection.planApproval = {
      required: true,
      status: 'approved',
      approvedId: id,
      planVersion,
      approvedVersion: planVersion,
      approvedAt: 1_800_000_000_000,
      rejections: [],
      leadRevising: false,
    };
    jobs.storage.saveCommand('owner', run.id, id, { id, status: 'queued', planVersion });
    send({ type: 'observation', observation: initial });
    send({ type: 'library_restart', previousSolverRunId: 'solver-first', solverRunId: 'solver-next', round: 1 });
    const next = nativeObservation('solver-next', 2);
    next.inspection.planApproval = { required: false, status: 'not-required', rejections: [], leadRevising: false };
    send({ type: 'observation', observation: next });
    const persisted = jobs.storage.getRun('owner', run.id)!;
    expect(persisted.initialPlanApproval).toEqual({
      solverRunId: 'solver-first',
      receipt: initial.inspection.planApproval,
    });
    expect(persisted.observation?.solverRunId).toBe('solver-next');
    expect(jobs.commandReceipt('owner', run.id, id)).toMatchObject({ id, status: 'approved', planVersion });
    expect(run.result).toBeUndefined();
    runner.calls[0].finish({ status: 'incomplete', proof: '', report: {} });
    await tick();
  });

  it('saves the new round evidence delivered during cancellation without accepting a late result', async () => {
    const { jobs, runner } = setup(),
      run = jobs.create('owner', input(), provider);
    await tick();
    const { send } = runner.calls[0]!;
    send({ type: 'observation', observation: observation(run.id, 'solver-first', 1) });
    jobs.cancel('owner', run.id);
    send({ type: 'library_restart', previousSolverRunId: 'unrelated', solverRunId: 'solver-next', round: 1 });
    expect(run.observation?.solverRunId).toBe('solver-first');
    send({ type: 'library_restart', previousSolverRunId: 'solver-first', solverRunId: 'solver-next', round: 1 });
    send({ type: 'observation', observation: observation(run.id, 'solver-next', 2) });
    send({ type: 'result', result: result() });
    expect(run).toMatchObject({
      status: 'cancelled',
      phase: 'cancelled',
      observation: { solverRunId: 'solver-next', acceptance: 'not-assessed' },
    });
    expect(run.result).toBeUndefined();
    expect(jobs.storage.listObservations('owner', run.id).map(item => item.solverRunId)).toEqual([
      'solver-first',
      'solver-next',
    ]);
  });

  it('starts queued jobs in order, respects concurrency and rejects excess active work', async () => {
    const { jobs, runner } = setup(2, 4);
    const runs = Array.from({ length: 4 }, (_, index) =>
      jobs.create('owner', { ...input(), task: `Task ${index}` }, provider),
    );
    expect(() => jobs.create('owner', input(), provider)).toThrow(/队列已满/);
    await tick();
    expect(runner.calls.map(call => call.input.id)).toEqual(runs.slice(0, 2).map(run => run.id));
    expect(runs.map(run => run.status)).toEqual(['running', 'running', 'queued', 'queued']);
    runner.calls[0].finish();
    await tick();
    expect(runner.calls[2].input.id).toBe(runs[2].id);
    runner.calls[1].finish();
    await tick();
    expect(runner.calls[3].input.id).toBe(runs[3].id);
    runner.calls[2].finish();
    runner.calls[3].finish();
    await tick();
    expect(runner.peak).toBe(2);
    expect(runner.active).toBe(0);
    expect(runs.every(run => run.status === 'completed')).toBe(true);
    expect(runner.calls.every(call => call.input.input.apiKey === '')).toBe(true);
  });

  it('pins the default catalog at creation and keeps the originating version on continuation', async () => {
    const { jobs, runner } = setup();
    const firstCatalog = jobs.knowledge.importCatalog('owner', buildTheoremKnowledge([known('first')]));
    const original = jobs.create('owner', input(), provider);
    expect(original.knowledgeDigest).toBe(firstCatalog.digest);
    await tick();
    const secondCatalog = jobs.knowledge.importCatalog('owner', buildTheoremKnowledge([known('second')]));
    const queued = jobs.create('owner', input(), provider);
    expect(queued.knowledgeDigest).toBe(secondCatalog.digest);
    const continued = jobs.create(
      'owner',
      {
        ...input(),
        continueFrom: { runId: original.id, taskId: 'goal', commit: 'a'.repeat(40), label: 'original proof' },
      },
      provider,
      {
        runId: original.id,
        taskId: 'goal',
        commit: 'a'.repeat(40),
        label: 'original proof',
        file: '/tmp/fixture-source',
        source: 'theorem example : True := by trivial',
      },
    );
    expect(continued.knowledgeDigest).toBe(firstCatalog.digest);
    jobs.knowledge.importCatalog('owner', buildTheoremKnowledge([known('third')]));
    runner.calls[0]!.finish();
    await tick();
    expect(runner.calls[1]!.input.id).toBe(queued.id);
    expect(runner.calls[1]!.input.input.knowledgeDigest).toBe(secondCatalog.digest);
    expect(runner.calls[1]!.input.knowledgeCatalog?.entries).toHaveLength(2);
    runner.calls[1]!.finish();
    await tick();
    expect(runner.calls[2]!.input.id).toBe(continued.id);
    expect(runner.calls[2]!.input.input.knowledgeDigest).toBe(firstCatalog.digest);
    expect(runner.calls[2]!.input.knowledgeCatalog?.entries).toHaveLength(1);
    runner.calls[2]!.finish();
    await tick();
  });

  it('does not add new historical knowledge to a continuation of a run that had none', async () => {
    const { jobs } = setup();
    const original = jobs.create('owner', input(), provider);
    jobs.knowledge.importCatalog('owner', buildTheoremKnowledge([known('later')]));
    const reference = { runId: original.id, taskId: 'goal', commit: 'a'.repeat(40), label: 'original proof' };
    const continued = jobs.create('owner', { ...input(), continueFrom: reference }, provider, {
      ...reference,
      file: '/tmp/fixture-source',
      source: 'theorem example : True := by trivial',
    });
    expect(original.knowledgeDigest).toBeUndefined();
    expect(continued.knowledgeDigest).toBeUndefined();
  });

  it('keeps an explicit no-history choice when recreating an archived run', async () => {
    const { jobs, runner } = setup();
    const catalog = jobs.knowledge.importCatalog('owner', buildTheoremKnowledge([known('existing')]));
    const original = jobs.create('owner', { ...input(), knowledgeDigest: null }, provider);
    await tick();
    runner.calls[0]!.finish();
    await tick();
    const archive = jobs.storage.exportRun('owner', original);
    const draft = decodeTaskDraft(JSON.parse(JSON.stringify(archive)));
    expect(draft.knowledgeDigest).toBeNull();
    const recreated = jobs.create('owner', { ...input(), knowledgeDigest: draft.knowledgeDigest }, provider);
    const automatic = jobs.create('owner', input(), provider);
    expect(recreated.knowledgeDigest).toBeNull();
    expect(automatic.knowledgeDigest).toBe(catalog.digest);
    await tick();
    expect(runner.calls[1]!.input.knowledgeCatalog).toBeUndefined();
    runner.calls[1]!.finish();
    await tick();
    expect(runner.calls[2]!.input.knowledgeCatalog?.entries).toHaveLength(1);
    runner.calls[2]!.finish();
  });

  it('prevents another owner from reading or cancelling a job', async () => {
    const { jobs, runner } = setup();
    const run = jobs.create('alice', input(), provider);
    await tick();
    expect(jobs.list('bob')).toEqual([]);
    expect(jobs.get('bob', run.id)).toBeUndefined();
    expect(jobs.cancel('bob', run.id)).toBeUndefined();
    expect(run.status).toBe('running');
    expect(runner.calls[0].signal.aborted).toBe(false);
    runner.calls[0].finish();
    await tick();
    expect(jobs.get('alice', run.id)?.result?.status).toBe('evaluated_passed');
    expect(jobs.get('bob', run.id)).toBeUndefined();
  });

  it('refuses to remove queued or running jobs without cancelling them or changing their order', async () => {
    const { jobs, runner } = setup();
    const first = jobs.create('owner', input('sk-first-active-secret'), provider);
    const second = jobs.create('owner', input('sk-second-queued-secret'), provider);
    expect(jobs.remove('owner', first.id)).toBe('active');
    expect(jobs.remove('owner', second.id)).toBe('active');
    await tick();
    expect(jobs.remove('owner', first.id)).toBe('active');
    expect(jobs.remove('owner', second.id)).toBe('active');
    expect([first.status, second.status]).toEqual(['running', 'queued']);
    expect(runner.calls).toHaveLength(1);
    expect(runner.calls[0].signal.aborted).toBe(false);
    expect(runner.calls[0].input.input.apiKey).toBe('sk-first-active-secret');
    runner.calls[0].finish();
    await tick();
    expect(runner.calls[1].input.id).toBe(second.id);
    expect(runner.calls[1].input.input.apiKey).toBe('sk-second-queued-secret');
    expect(runner.calls[1].signal.aborted).toBe(false);
    runner.calls[1].finish();
    await tick();
    expect([first.status, second.status]).toEqual(['completed', 'completed']);
  });

  it.each(['completed', 'cancelled', 'error'] as const)(
    "removes only the owner's %s record and leaves other work intact",
    async status => {
      const { jobs, runner } = setup();
      const run = jobs.create('alice', input(), provider);
      const other = jobs.create('bob', input('sk-other-owner-secret'), provider);
      await tick();
      if (status === 'completed') runner.calls[0].finish();
      else if (status === 'error') runner.calls[0].fail(new Error('Test worker failed'));
      else jobs.cancel('alice', run.id);
      await tick();
      expect(run.status).toBe(status);
      expect(jobs.remove('bob', run.id)).toBe('missing');
      expect(jobs.remove('alice', 'unknown-run')).toBe('missing');
      expect(jobs.get('alice', run.id)).toBe(run);
      expect(jobs.remove('alice', run.id)).toBe('deleted');
      expect(jobs.remove('alice', run.id)).toBe('missing');
      expect(jobs.get('alice', run.id)).toBeUndefined();
      expect(jobs.list('alice')).toEqual([]);
      expect(jobs.list('bob')).toEqual([other]);
      expect(other.status).toBe('running');
      expect(runner.calls[1].input.id).toBe(other.id);
      expect(runner.calls[1].signal.aborted).toBe(false);
      expect(runner.calls[1].input.input.apiKey).toBe('sk-other-owner-secret');
      runner.calls[1].finish();
      await tick();
      expect(other.status).toBe('completed');
    },
  );

  it("cleans a cancelled worker's credential and starts waiting work after its record is removed", async () => {
    const { jobs, runner } = setup();
    const cancelled = jobs.create('owner', input('sk-cancelled-worker-secret'), provider);
    const waiting = jobs.create('owner', input('sk-waiting-worker-secret'), provider);
    await tick();
    jobs.cancel('owner', cancelled.id);
    expect(jobs.remove('owner', cancelled.id)).toBe('deleted');
    expect(jobs.get('owner', cancelled.id)).toBeUndefined();
    expect(runner.calls[0].signal.aborted).toBe(true);
    expect(runner.active).toBe(1);
    expect(waiting.status).toBe('queued');
    await tick();
    expect(runner.calls[0].input.input.apiKey).toBe('');
    expect(runner.calls).toHaveLength(2);
    expect(runner.calls[1].input.id).toBe(waiting.id);
    expect(runner.calls[1].signal.aborted).toBe(false);
    expect(runner.calls[1].input.input.apiKey).toBe('sk-waiting-worker-secret');
    expect(runner.peak).toBe(1);
    runner.calls[1].finish();
    await tick();
    expect(waiting.status).toBe('completed');
    expect(runner.calls[1].input.input.apiKey).toBe('');
  });

  it("frees a session's record limit by removing finished history while preserving other owners and the queue", async () => {
    const { jobs, runner } = setup();
    const history = [];
    for (let index = 0; index < webLimits.maxRuns; index++) {
      history.push(jobs.create('alice', { ...input(), task: `History ${index}` }, provider));
      await tick();
      runner.calls[index].finish();
      await tick();
    }
    expect(jobs.list('alice')).toHaveLength(40);
    expect(() => jobs.create('alice', input(), provider)).toThrow(/条运行记录.*删除已结束.*重试/);
    const other = jobs.create('bob', input('sk-other-running-secret'), provider);
    await tick();
    expect(jobs.remove('alice', history[0].id)).toBe('deleted');
    const next = jobs.create('alice', input('sk-new-history-secret'), provider);
    expect(jobs.list('alice')).toHaveLength(webLimits.maxRuns);
    expect(jobs.list('alice')).not.toContain(history[0]);
    expect(jobs.list('bob')).toEqual([other]);
    expect(next.status).toBe('queued');
    expect(runner.calls[webLimits.maxRuns].signal.aborted).toBe(false);
    expect(runner.calls[webLimits.maxRuns].input.input.apiKey).toBe('sk-other-running-secret');
    runner.calls[webLimits.maxRuns].finish();
    await tick();
    expect(runner.calls[webLimits.maxRuns + 1].input.id).toBe(next.id);
    runner.calls[webLimits.maxRuns + 1].finish();
    await tick();
    expect(next.status).toBe('completed');
    expect(runner.calls.every(call => call.input.input.apiKey === '')).toBe(true);
  });

  it('normalizes legacy jobs to the standard library and preserves explicit Mathlib in worker and public records', async () => {
    const { jobs, runner } = setup(2);
    const standard = jobs.create('owner', input(), provider);
    const mathlib = jobs.create('owner', { ...input(), environment: 'mathlib' }, provider);
    expect(standard.environment).toBe('standard');
    expect(mathlib.environment).toBe('mathlib');
    await tick();
    expect(runner.calls.map(call => call.input.input.environment)).toEqual(['standard', 'mathlib']);
    runner.calls.forEach(call => call.finish());
    await tick();
    expect(jobs.get('owner', standard.id)?.environment).toBe('standard');
    expect(jobs.list('owner').map(run => run.environment)).toEqual(['mathlib', 'standard']);
  });

  it('cancels queued work without starting it and clears the retained queued credential', async () => {
    const { jobs, runner } = setup();
    const active = jobs.create('owner', input('sk-active-credential'), provider);
    const queued = jobs.create('owner', input('sk-queued-credential'), provider);
    await tick();
    expect(queued.status).toBe('queued');
    expect(jobs.cancel('owner', queued.id)?.status).toBe('cancelled');
    // This private lifecycle check verifies that a secret cannot survive in an unstarted job.
    const records = (jobs as unknown as { jobs: Map<string, { input: WebRunInput }> }).jobs;
    expect(records.get(queued.id)?.input.apiKey).toBe('');
    expect(jobs.cancel('owner', active.id)?.status).toBe('cancelled');
    await tick();
    expect(runner.calls).toHaveLength(1);
    expect(runner.calls[0].signal.aborted).toBe(true);
    expect(runner.calls[0].input.input.apiKey).toBe('');
    expect(active.finishedAt).toBeTruthy();
    expect(queued.finishedAt).toBeTruthy();
  });

  it('keeps cancellation terminal even when a worker sends a late result', async () => {
    const { jobs, runner } = setup();
    const cancelled = jobs.create('owner', input(), provider);
    const next = jobs.create('owner', input(), provider);
    await tick();
    jobs.cancel('owner', cancelled.id);
    const eventCount = cancelled.events.length;
    runner.calls[0].send({ type: 'result', result: result() });
    runner.calls[0].send({ type: 'progress', event: 'late', message: 'Late worker output' });
    runner.calls[0].send({ type: 'progress', event: 'evaluation_started', message: 'Late evaluation' });
    runner.calls[0].send({
      type: 'artifact',
      artifact: {
        source: 'by trivial',
        workerId: 'solver',
        capturedAt: '2026-10-17T00:00:00.000Z',
        status: 'candidate',
      },
    });
    await tick();
    expect(cancelled.status).toBe('cancelled');
    expect(cancelled.result).toBeUndefined();
    expect(cancelled.artifact).toBeUndefined();
    expect(cancelled.events).toHaveLength(eventCount);
    expect(cancelled.timings?.evaluating).toBeUndefined();
    expect(runner.calls[1].input.id).toBe(next.id);
    runner.calls[1].finish();
    await tick();
    expect(next.status).toBe('completed');
  });

  it('preserves Lean acceptance when cancellation arrives during worker cleanup', async () => {
    const { jobs, runner } = setup();
    const run = jobs.create('owner', input(), provider);
    await tick();
    const call = runner.calls[0];
    call.send({ type: 'result', result: result() });
    try {
      jobs.cancel('owner', run.id);
      expect(call.signal.aborted).toBe(false);
    } finally {
      call.end();
    }
    await tick();
    expect(run.status).toBe('completed');
    expect(run.result).toEqual(result());
  });

  it('keeps only the latest redacted candidate without changing phase or proof acceptance', async () => {
    const { jobs, runner } = setup();
    const key = 'sk-live-source-secret';
    const run = jobs.create('owner', input(key), provider);
    await tick();
    runner.calls[0].send({ type: 'progress', event: 'proof_check_started', message: 'Checking candidate' });
    const count = run.events.length;
    const first = {
      source: `-- ${key}\nby sorry`,
      workerId: 'solver',
      capturedAt: '2026-10-17T00:00:00.000Z',
      status: 'candidate' as const,
    };
    runner.calls[0].send({ type: 'artifact', artifact: first });
    expect(run.artifact).toEqual({ ...first, source: '-- [REDACTED]\nby sorry' });
    expect(run.status).toBe('running');
    expect(run.phase).toBe('proof_check_started');
    expect(run.result).toBeUndefined();
    expect(run.events).toHaveLength(count);
    const second = { ...first, source: 'by trivial', workerId: 'engineer', capturedAt: '2026-10-17T00:00:01.000Z' };
    runner.calls[0].send({ type: 'artifact', artifact: second });
    expect(jobs.get('owner', run.id)?.artifact).toEqual(second);
    expect(jobs.get('other-owner', run.id)).toBeUndefined();
    runner.calls[0].finish({ status: 'evaluated_rejected', proof: 'by trivial', report: { accepted: false } });
    await tick();
    runner.calls[0].send({ type: 'artifact', artifact: first });
    expect(run.artifact).toEqual(second);
    expect(run.status).toBe('completed');
    expect(run.result?.status).toBe('evaluated_rejected');
    expect(JSON.stringify(run)).not.toContain(key);
  });

  it('retains first phase boundaries after activity-log rotation and repeated progress events', async () => {
    const { jobs, runner } = setup();
    vi.useFakeTimers({ toFake: ['Date'] });
    try {
      vi.setSystemTime('2026-10-16T00:00:00.000Z');
      const run = jobs.create('owner', { ...input(), environment: 'mathlib' }, provider);
      vi.setSystemTime('2026-10-16T00:00:10.000Z');
      await tick();
      vi.setSystemTime('2026-10-16T00:02:10.000Z');
      runner.calls[0].send({ type: 'progress', event: 'solve_started', message: 'Solving' });
      vi.setSystemTime('2026-10-16T00:02:20.000Z');
      for (let index = 0; index < 210; index++)
        runner.calls[0].send({ type: 'progress', event: 'worker_activity', message: 'Working' });
      expect(run.events).toHaveLength(200);
      expect(run.events.some(event => event.type === 'solve_started')).toBe(false);
      runner.calls[0].send({ type: 'progress', event: 'solve_started', message: 'Repeated progress' });
      vi.setSystemTime('2026-10-16T00:02:40.000Z');
      runner.calls[0].send({ type: 'progress', event: 'evaluation_started', message: 'Evaluating' });
      runner.calls[0].finish();
      await tick();
      expect(jobs.get('owner', run.id)?.timings).toEqual({
        preparing: '2026-10-16T00:00:10.000Z',
        solving: '2026-10-16T00:02:10.000Z',
        evaluating: '2026-10-16T00:02:40.000Z',
      });
      expect(run.status).toBe('completed');
    } finally {
      vi.useRealTimers();
    }
  });

  it('dates the last passing check or integration, through activity-log rotation', async () => {
    const { jobs, runner } = setup();
    vi.useFakeTimers({ toFake: ['Date'] });
    try {
      vi.setSystemTime('2026-10-16T00:00:00.000Z');
      const run = jobs.create('owner', input(), provider);
      await tick();
      const send = (event: string, details?: Extract<WorkerMessage, { type: 'progress' }>['details']) =>
        runner.calls[0].send({ type: 'progress', event, message: event, ...(details ? { details } : {}) });
      vi.setSystemTime('2026-10-16T00:01:00.000Z');
      send('solve_started');
      send('task_checked', { taskId: 'goal_1', passed: false });
      send('proof_checked', { passed: true, reused: true });
      expect(run.progressAt).toBeUndefined();
      vi.setSystemTime('2026-10-16T00:02:00.000Z');
      send('task_checked', { taskId: 'goal_1', passed: true });
      vi.setSystemTime('2026-10-16T00:03:00.000Z');
      for (let index = 0; index < 210; index++) send('worker_activity');
      send('task_recheck_finished', { taskId: 'goal_1', passed: false });
      expect(run.progressAt).toBe('2026-10-16T00:02:00.000Z');
      vi.setSystemTime('2026-10-16T00:04:00.000Z');
      send('task_integrated', { taskId: 'goal_1' });
      expect(run.progressAt).toBe('2026-10-16T00:04:00.000Z');
      runner.calls[0].finish();
      await tick();
    } finally {
      vi.useRealTimers();
    }
  });

  it('retains structured module evidence through log rotation and cleans concurrent intervals on cancellation', async () => {
    const { jobs, runner } = setup();
    const run = jobs.create('owner', { ...input(), workers: 2 }, provider);
    await tick();
    const send = (event: string, details?: Extract<WorkerMessage, { type: 'progress' }>['details']) =>
      runner.calls[0].send({ type: 'progress', event, message: event, ...(details ? { details } : {}) });
    send('turn_started', { workerId: 'solver', turn: 1 });
    send('turn_started', { workerId: 'engineer', turn: 1 });
    send('proof_check_started', { workerId: 'solver', turn: 1 });
    expect(run.modules?.M1?.activeWorkers).toEqual(['engineer']);
    expect(run.modules?.M2?.activeWorkers).toEqual(['solver']);
    const firstAt = run.modules?.M1?.firstAt;
    for (let index = 0; index < 205; index++) send('worker_activity', { workerId: 'engineer' });
    expect(run.events).toHaveLength(200);
    expect(run.events.some(event => event.type === 'turn_started')).toBe(false);
    expect(run.modules?.M1?.eventCount).toBe(207);
    expect(run.modules?.M1?.firstAt).toBe(firstAt);
    expect(run.modules?.M2?.lastEvent.details).toEqual({ workerId: 'solver', turn: 1 });
    jobs.cancel('owner', run.id);
    expect(run.modules?.M1?.activeWorkers).toEqual([]);
    expect(run.modules?.M2?.activeWorkers).toEqual([]);
    send('turn_started', { workerId: 'solver', turn: 2 });
    expect(run.modules?.M1?.eventCount).toBe(207);
    await tick();
  });

  it('keeps candidate observations separate from acceptance and clears activity on evaluation and completion', async () => {
    const { jobs, runner } = setup();
    const run = jobs.create('owner', { ...input(), workers: 2 }, provider);
    await tick();
    runner.calls[0].send({
      type: 'progress',
      event: 'turn_started',
      message: 'Constructing',
      details: { workerId: 'engineer' },
    });
    runner.calls[0].send({
      type: 'progress',
      event: 'proof_checked',
      message: 'Checked',
      details: { workerId: 'solver', passed: true },
    });
    expect(run.status).toBe('running');
    expect(run.result).toBeUndefined();
    runner.calls[0].send({
      type: 'progress',
      event: 'evaluation_started',
      message: 'Evaluating',
      details: { workerId: 'solver' },
    });
    expect(run.modules?.M1?.activeWorkers).toEqual([]);
    expect(run.modules?.S3?.activeWorkers).toEqual(['solver']);
    runner.calls[0].finish({
      status: 'evaluated_failed',
      proof: 'by trivial',
      report: { evaluator: { status: 'failed' } },
    });
    await tick();
    expect(run.status).toBe('completed');
    expect(run.result?.status).toBe('evaluated_failed');
    expect(run.modules?.S3?.activeWorkers).toEqual([]);
    expect(run.events.at(-1)?.message).not.toContain('通过独立 Lean 验收');
  });

  it('sanitizes custom-runner metadata after credential redaction and before copying it to module snapshots', async () => {
    const { jobs, runner } = setup();
    const key = 'sk-private-worker';
    const run = jobs.create('owner', input(key), provider);
    await tick();
    runner.calls[0].send({
      type: 'progress',
      event: 'context_compiled',
      message: `Context ${key}`,
      details: { workerId: key, usedBytes: 0, maxBytes: 1_024, instructions: key, threadId: 'private-thread' } as never,
    });
    expect(run.events.at(-1)?.details).toEqual({ usedBytes: 0, maxBytes: 1_024 });
    expect(run.modules?.M4?.lastEvent.details).toEqual({ usedBytes: 0, maxBytes: 1_024 });
    expect(run.modules?.M4?.lastEvent.message).toBe('Context [REDACTED]');
    expect(JSON.stringify(run)).not.toMatch(/sk-private-worker|private-thread|instructions|threadId/);
    runner.calls[0].finish();
    await tick();
  });

  it('redacts credentials from submitted text, worker events, nested reports and proof output', async () => {
    const { jobs, runner } = setup();
    const key = 'sk-quote-"-slash-\\-test';
    const run = jobs.create(
      'owner',
      { ...input(key), task: `Test ${key}`, source: `-- ${key}\ntheorem example : True := by sorry` },
      provider,
    );
    expect(JSON.stringify(run)).not.toContain(key);
    expect(run).not.toHaveProperty('apiKey');
    await tick();
    expect(runner.calls[0].input.input.apiKey).toBe(key);
    runner.calls[0].send({ type: 'progress', event: `check-${key}`, message: `Provider says ${key}` });
    runner.calls[0].finish({
      status: 'evaluated_passed',
      proof: `-- ${key}\nby trivial`,
      report: { message: `Receipt ${key}`, nested: [{ token: key }] },
    });
    await tick();
    const serialized = JSON.stringify(jobs.list('owner'));
    expect(serialized).not.toContain(JSON.stringify(key).slice(1, -1));
    expect(run.task).toBe('Test [REDACTED]');
    expect(run.source).toContain('-- [REDACTED]');
    expect(run.events.some(event => event.message.includes('[REDACTED]'))).toBe(true);
    expect(run.result?.report).toEqual({ message: 'Receipt [REDACTED]', nested: [{ token: '[REDACTED]' }] });
    expect(run.result?.proof).toContain('[REDACTED]');
    expect(runner.calls[0].input.input.apiKey).toBe('');
  });

  it("stores Agent actions apart from the activity log and saves the run's count at most every two seconds", async () => {
    const { jobs, runner } = setup();
    const key = 'sk-test-action-secret';
    const run = jobs.create('owner', input(key), provider);
    await tick();
    const action = (itemId: string) => ({
      type: 'action' as const,
      action: {
        workerId: 'solver',
        itemId,
        phase: 'completed' as const,
        kind: 'command' as const,
        status: 'done' as const,
        command: `echo ${key}`,
      },
    });
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
    try {
      for (let index = 1; index <= 3; index++) runner.calls[0].send(action(`1:item-${index}`));
      expect(run.actions).toEqual({ count: 3 });
      expect(run.events.some(event => event.message.includes('echo'))).toBe(false);
      expect(jobs.storage.getRun('owner', run.id)?.actions).toBeUndefined();
      vi.advanceTimersByTime(2_000);
      expect(jobs.storage.getRun('owner', run.id)?.actions).toEqual({ count: 3 });
      const stored = jobs.storage.listActionsAfter('owner', run.id, 1, 10);
      expect(stored.map(item => [item.sequence, item.itemId, item.command])).toEqual([
        [2, '1:item-2', 'echo [REDACTED]'],
        [3, '1:item-3', 'echo [REDACTED]'],
      ]);
      expect(stored[0].at).toMatch(/^\d{4}-\d\d-\d\dT/u);
      // A progress event saves the run at once, and with it the newest count.
      runner.calls[0].send(action('1:item-4'));
      runner.calls[0].send({ type: 'progress', event: 'solve_started', message: 'Solving' });
      expect(jobs.storage.getRun('owner', run.id)?.actions).toEqual({ count: 4 });
      for (let index = 5; index <= 3_005; index++) runner.calls[0].send(action(`1:item-${index}`));
      expect(run.actions).toEqual({ count: 3_000, dropped: 5 });
      expect(jobs.storage.listActionsAfter('owner', run.id, 2_999, 10).map(item => item.sequence)).toEqual([3_000]);
    } finally {
      vi.useRealTimers();
    }
    runner.calls[0].finish();
    await tick();
  });

  it('keeps a delayed action-count save failure inside the timer and persists the count at the next checkpoint', async () => {
    const { jobs, runner } = setup();
    const key = 'sk-delayed-action-fixture',
      run = jobs.create('owner', input(key), provider);
    await tick();
    const action = (itemId: string) => ({
      type: 'action' as const,
      action: {
        workerId: 'solver',
        itemId,
        phase: 'completed' as const,
        kind: 'command' as const,
        status: 'done' as const,
        command: `echo ${key}`,
      },
    });
    const save = vi.spyOn(jobs.storage, 'saveRun');
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
    try {
      runner.calls[0]!.send(action('1:first'));
      const version = jobs.version('owner');
      save.mockImplementationOnce(() => {
        throw new Error(`disk unavailable ${key}`);
      });
      expect(() => vi.advanceTimersByTime(2_000)).not.toThrow();
      expect(run.error).toBe('运行状态未能保存；服务恢复后请重新查看。');
      expect(jobs.version('owner')).not.toBe(version);
      expect(run.status).toBe('running');
      expect(runner.calls[0]!.signal.aborted).toBe(false);
      expect(jobs.storage.listActionsAfter('owner', run.id, 0, 10)).toHaveLength(1);
      runner.calls[0]!.send(action('1:second'));
      runner.calls[0]!.send({ type: 'progress', event: 'solve_started', message: 'Checkpoint after storage recovery' });
      expect(jobs.storage.getRun('owner', run.id)?.actions).toEqual({ count: 2 });
      expect(JSON.stringify(jobs.storage.getRun('owner', run.id))).not.toContain(key);
      runner.calls[0]!.finish();
      await tick();
      expect(run.status).toBe('completed');
      expect(run.result?.status).toBe('evaluated_passed');
      expect(runner.calls[0]!.input.input.apiKey).toBe('');
    } finally {
      save.mockRestore();
      vi.useRealTimers();
    }
  });

  it('does not write a delayed action count after forgetting its owner', async () => {
    const { jobs, runner } = setup();
    const run = jobs.create('alice', input(), provider);
    await tick();
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
    try {
      runner.calls[0]!.send({
        type: 'action',
        action: {
          workerId: 'solver',
          itemId: '1:first',
          phase: 'completed',
          kind: 'message',
          status: 'done',
          text: 'Fixture action',
        },
      });
      jobs.forget('alice');
      jobs.storage.deleteOwner('alice');
      await tick();
      const save = vi.spyOn(jobs.storage, 'saveRun');
      try {
        vi.advanceTimersByTime(2_000);
        expect(save).not.toHaveBeenCalled();
        expect(jobs.storage.getRun('alice', run.id)).toBeUndefined();
        expect(jobs.storage.listActionsAfter('alice', run.id, 0, 10)).toEqual([]);
      } finally {
        save.mockRestore();
      }
    } finally {
      vi.useRealTimers();
    }
  });

  it('redacts a long key pasted into task text before deriving its truncated public title', async () => {
    const { jobs } = setup();
    const key = 'sk-long-credential-' + '1234567890abcdef'.repeat(10);
    const run = jobs.create('owner', { ...input(key), task: `${key} prove this theorem` }, provider);
    expect(run.title).toBe('[REDACTED] prove this theorem');
    expect(JSON.stringify(run)).not.toContain(key.slice(0, 60));
    expect(jobs.list('owner')[0].title).toBe(run.title);
    expect(jobs.get('owner', run.id)?.task).toBe('[REDACTED] prove this theorem');
    jobs.cancel('owner', run.id);
  });

  it.each(['throw', 'message'] as const)(
    'redacts %s failures and clears credentials after a failed worker',
    async mode => {
      const { jobs, runner } = setup();
      const key = 'sk-failure-secret';
      const run = jobs.create('owner', input(key), provider);
      await tick();
      if (mode === 'throw') runner.calls[0].fail(new Error(`Request failed with ${key}`));
      else {
        runner.calls[0].send({ type: 'error', message: `Request failed with ${key}` });
        runner.calls[0].end();
      }
      await tick();
      expect(run.status).toBe('error');
      expect(run.error).toContain('[REDACTED]');
      expect(JSON.stringify(run)).not.toContain(key);
      expect(runner.calls[0].input.input.apiKey).toBe('');
    },
  );

  it('distinguishes a terminal runtime error from a completed proof attempt', async () => {
    const { jobs, runner } = setup();
    const failed = jobs.create('owner', input(), provider);
    await tick();
    runner.calls[0].finish({ status: 'runtime_error', proof: '', report: { reason: 'worker unavailable' } });
    await tick();
    expect(failed.status).toBe('error');
    expect(failed.result?.status).toBe('runtime_error');
    const unproved = jobs.create('owner', input(), provider);
    await tick();
    runner.calls[1].finish({ status: 'evaluated_rejected', proof: 'by sorry', report: { accepted: false } });
    await tick();
    expect(unproved.status).toBe('completed');
    expect(unproved.result?.status).toBe('evaluated_rejected');
    expect(unproved.events.at(-1)?.message).not.toContain('通过独立 Lean 验收');
  });

  it("reports global queue positions without other owners' runs and clears them once started", async () => {
    const { jobs, runner } = setup(1, 4);
    const first = jobs.create('alice', input(), provider);
    const second = jobs.create('bob', input(), provider),
      third = jobs.create('alice', input(), provider);
    await tick();
    expect(first.status).toBe('running');
    expect(first.queue).toBeUndefined();
    expect(second.queue).toEqual({ position: 1, ahead: 0, running: 1, slots: 1 });
    expect(third.queue).toEqual({ position: 2, ahead: 1, running: 1, slots: 1 });
    expect(JSON.stringify(jobs.list('alice'))).not.toContain(second.id);
    const version = jobs.version('alice');
    jobs.cancel('bob', second.id);
    expect(second.queue).toBeUndefined();
    expect(third.queue).toMatchObject({ position: 1, ahead: 0 });
    expect(jobs.version('alice')).not.toBe(version);
    runner.calls[0].finish();
    await tick();
    expect(third.status).toBe('running');
    expect(third.queue).toBeUndefined();
    expect(() => {
      for (let index = 0; index < 4; index++) jobs.create('carol', input(), provider);
    }).toThrow('运行队列已满：1 个任务正在运行，3 个在排队。');
  });

  it.each([false, true])(
    'reindexes and notifies remaining owners after forgetting queued work (delete failure: %s)',
    async deleteFails => {
      const { jobs, runner } = setup();
      const active = jobs.create('carol', input(), provider);
      const removed = jobs.create('alice', input(), provider);
      const waiting = jobs.create('bob', input(), provider);
      await tick();
      expect(waiting.queue).toEqual({ position: 2, ahead: 1, running: 1, slots: 1 });
      const version = jobs.version('bob'),
        notify = vi.fn(),
        unsubscribe = jobs.subscribe('bob', notify);
      const deletion = vi.spyOn(jobs.storage, 'deleteRun');
      if (deleteFails)
        deletion.mockImplementationOnce(() => {
          throw new Error('delete unavailable');
        });
      try {
        if (deleteFails) expect(() => jobs.forget('alice')).toThrow('delete unavailable');
        else jobs.forget('alice');
        await tick();
        expect(jobs.list('alice')).toEqual([]);
        expect(removed.status).toBe('cancelled');
        expect(waiting.queue).toEqual({ position: 1, ahead: 0, running: 1, slots: 1 });
        expect(jobs.version('bob')).not.toBe(version);
        expect(notify).toHaveBeenCalledTimes(1);
        expect(notify).toHaveBeenCalledWith(jobs.version('bob'));
        expect(active.status).toBe('running');
        expect(runner.calls).toHaveLength(1);
        expect(runner.calls[0]!.signal.aborted).toBe(false);
      } finally {
        unsubscribe();
        deletion.mockRestore();
      }
    },
  );

  it('keeps the worker failure category and marks runner and restart failures', async () => {
    const { jobs, runner } = setup(2);
    const limited = jobs.create('owner', input(), provider),
      broken = jobs.create('owner', input(), provider);
    await tick();
    runner.calls[0].finish({
      status: 'incomplete',
      proof: '',
      report: { failure: { kind: 'rate_limit', reason: 'math_model_concurrency_limit' } },
    });
    runner.calls[1].fail(new Error('无法创建隔离运行环境，请检查 Docker 与 worker 镜像。'));
    await tick();
    expect(limited.failure).toEqual({ kind: 'rate_limit', reason: 'math_model_concurrency_limit' });
    expect(broken).toMatchObject({ status: 'error', failure: { kind: 'environment' } });
    const forged = jobs.create('owner', input(), provider);
    await tick();
    runner.calls[2].finish({
      status: 'incomplete',
      proof: '',
      report: { failure: { kind: 'network', reason: 'raw provider text' } },
    });
    await tick();
    expect(forged.failure).toBeUndefined();
    const storage = jobs.storage,
      started = [jobs.create('owner', input(), provider), jobs.create('owner', input(), provider)];
    const next = jobs.create('owner', input(), provider);
    await tick();
    expect(started.map(item => item.status)).toEqual(['running', 'running']);
    expect(next.queue).toBeDefined();
    // A crash never closes the old queue; only the restarted one is cleaned up.
    queues.splice(queues.indexOf(jobs), 1);
    const restarted = new WebJobs(new ControlledRunner(), { concurrency: 1, queueLimit: 8 }, { storage });
    queues.push(restarted);
    for (const id of [...started.map(item => item.id), next.id])
      expect(restarted.get('owner', id)).toMatchObject({
        status: 'error',
        phase: 'interrupted',
        failure: { kind: 'interrupted' },
      });
    expect(restarted.get('owner', next.id)?.queue).toBeUndefined();
  });

  it('forgets expired owners and shuts down without starting waiting work', async () => {
    const { jobs, runner } = setup();
    const expired = jobs.create('expired-owner', input(), provider);
    const waiting = jobs.create('remaining-owner', input(), provider);
    await tick();
    jobs.forget('expired-owner');
    expect(jobs.get('expired-owner', expired.id)).toBeUndefined();
    expect(runner.calls[0].signal.aborted).toBe(true);
    await jobs.close();
    expect(runner.calls).toHaveLength(1);
    expect(waiting.status).toBe('cancelled');
    expect(runner.calls[0].input.input.apiKey).toBe('');
    expect(jobs.list('remaining-owner')).toEqual([]);
    expect(() => jobs.create('owner', input(), provider)).toThrow(/服务正在停止/);
  });
});
