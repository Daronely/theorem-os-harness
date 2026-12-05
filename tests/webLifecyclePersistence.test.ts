import crypto from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { AgentActivity } from '../apps/web/client/agentActivity';
import type { WebObservation } from '../apps/web/collaboration';
import { readWebConfig } from '../apps/web/config';
import { WebExplanations } from '../apps/web/explanations';
import { WebFormalizations } from '../apps/web/formalizations';
import type { WorkerFormalizationInput, WorkerFormalizationMessage } from '../apps/web/formalizationTypes';
import { WebJobs } from '../apps/web/jobs';
import type { WebRunner } from '../apps/web/runner';
import { createWebService } from '../apps/web/server';
import type {
  WebRun,
  WebRunInput,
  WorkerExplanationInput,
  WorkerExplanationMessage,
  WorkerInput,
  WorkerMessage,
} from '../apps/web/shared';
import { WebStorage } from '../apps/web/storage';
import { isAcceptedRun } from '../apps/web/presentation';
import { mathDigest } from '../src/math/mathRuntimeIo';
import { buildTheoremKnowledge } from '../src/solver/theoremKnowledge';

// Disposable files and a fake worker only. Calls retain the real input reference to check credential cleanup.
const KEY = 'sk-lifecycle-fixture-never-publish';
const provider = { id: 'fixture', name: 'Fixture', baseUrl: 'https://fixture.invalid/v1' };
const proof = 'theorem t : True := by trivial\n';
const input: WebRunInput = {
  providerId: provider.id,
  apiKey: KEY,
  model: 'fixture',
  effort: 'max',
  source: proof,
  task: 'Prove t',
  workers: 1,
  coordination: 'cooperative',
  maxTurns: 1,
  maxRunSeconds: 30,
};
const approvedRun = (): WebRun => {
  const { apiKey: _, ...visible } = input,
    now = new Date().toISOString();
  return {
    ...visible,
    environment: 'standard',
    id: crypto.randomUUID(),
    title: 'Fixture',
    status: 'completed',
    phase: 'evaluated_passed',
    createdAt: now,
    updatedAt: now,
    events: [],
    result: { status: 'evaluated_passed', proof, report: {} },
  };
};
const settle = async () => {
  for (let index = 0; index < 8; index++) await new Promise<void>(resolve => setImmediate(resolve));
};
type Kind = 'research' | 'formalization' | 'explanation';
type Call = {
  id: string;
  input: { apiKey: string };
  signal: AbortSignal;
  late(): void;
  end(): void;
  fail(error: Error): void;
};
class Runner implements WebRunner {
  calls: Call[] = [];
  reportResearch?: (message: WorkerMessage) => void;
  delayAbort = new Set<Kind>();
  async readiness() {
    return { ready: true, message: 'fixture' };
  }
  private wait(kind: Kind, id: string, input: { apiKey: string }, signal: AbortSignal, late: () => void) {
    return new Promise<void>((resolve, reject) => {
      this.calls.push({ id, input, signal, late, end: resolve, fail: reject });
      signal.addEventListener(
        'abort',
        () => {
          if (!this.delayAbort.has(kind)) reject(new Error('fixture_cancelled'));
        },
        { once: true },
      );
    });
  }
  run(value: WorkerInput, send: (message: WorkerMessage) => void, signal: AbortSignal) {
    this.reportResearch = send;
    return this.wait('research', value.id, value.input, signal, () => {
      send({ type: 'catalog', catalog: buildTheoremKnowledge([]) });
      send({ type: 'result', result: { status: 'evaluated_passed', proof, report: {} } });
    });
  }
  formalize(value: WorkerFormalizationInput, send: (message: WorkerFormalizationMessage) => void, signal: AbortSignal) {
    return this.wait('formalization', value.id, value, signal, () => {
      send({ type: 'activity', activity: { type: 'step', step: { round: 1, step: 'approved' } } });
      send({ type: 'result', status: 'approved', evidence: {} });
    });
  }
  explain(value: WorkerExplanationInput, send: (message: WorkerExplanationMessage) => void, signal: AbortSignal) {
    return this.wait('explanation', value.id, value, signal, () => {
      send({ type: 'progress', progress: { phase: 'writing', round: 1 } });
      send({ type: 'result', status: 'approved', evidence: {} });
    });
  }
}
type Service = {
  create(owner: string): string;
  cancel(owner: string, id: string): unknown;
  forget(owner: string): void;
  close(): Promise<void>;
  counts(): { running: number; queued: number };
};
const cleanups: (() => Promise<void>)[] = [];
// Inject failures at the save boundary used by each manager. Research can write directly through Rust.
function failSave(kind: Kind, storage: WebStorage, check: (value: unknown) => void) {
  if (kind === 'research') {
    const persist = storage.saveRun.bind(storage);
    return vi.spyOn(storage, 'saveRun').mockImplementation((owner, run, creation) => {
      check(run);
      persist(owner, run, creation);
    });
  }
  const persist = storage.saveRecord.bind(storage);
  return vi.spyOn(storage, 'saveRecord').mockImplementation((where, value, immutable) => {
    check(value);
    persist(where, value, immutable);
  });
}

function setup(kind: Kind, concurrency = 1, dataRoot?: string) {
  const root = dataRoot ?? fs.mkdtempSync(path.join(os.tmpdir(), 'web-lifecycle-'));
  const storage = new WebStorage(root),
    runner = new Runner();
  const limits = { concurrency, queueLimit: 8, perOwner: 3, recordsPerOwner: 8 };
  let service: Service;
  if (kind === 'research') {
    const jobs = new WebJobs(runner, limits, { storage });
    service = {
      create: owner => jobs.create(owner, { ...input }, provider).id,
      cancel: jobs.cancel.bind(jobs),
      forget: jobs.forget.bind(jobs),
      close: jobs.close.bind(jobs),
      counts: jobs.counts.bind(jobs),
    };
  } else if (kind === 'formalization') {
    const jobs = new WebFormalizations(runner, storage, limits);
    service = {
      create: owner =>
        jobs.create(
          owner,
          { original: 'Prove True.', environment: 'standard', effort: 'max', apiKey: KEY },
          provider,
          'fixture',
        ).id,
      cancel: jobs.cancel.bind(jobs),
      forget: jobs.forget.bind(jobs),
      close: jobs.close.bind(jobs),
      counts: jobs.counts.bind(jobs),
    };
  } else {
    const jobs = new WebExplanations(runner, storage, limits);
    service = {
      create(owner) {
        const run = approvedRun();
        storage.saveRun(owner, run);
        jobs.create(owner, run, {
          target: 't',
          language: 'zh',
          apiKey: KEY,
          provider,
          model: 'fixture',
          effort: 'max',
        });
        return run.id;
      },
      cancel: (owner, id) => jobs.cancel(owner, id, 't', 'zh'),
      forget: jobs.forget.bind(jobs),
      close: jobs.close.bind(jobs),
      counts: jobs.counts.bind(jobs),
    };
  }
  cleanups.push(async () => {
    vi.restoreAllMocks();
    // Dispose workers even when a regression prevents its manager from reaching abort.
    for (const call of runner.calls) call.end();
    await service.close();
    fs.rmSync(root, { recursive: true, force: true });
  });
  return { service, storage, runner };
}
afterEach(async () => {
  for (const cleanup of cleanups.splice(0).reverse()) await cleanup();
});

describe('research restart with partially written run state', () => {
  const restart = (root: string, writeTail?: (storage: WebStorage) => void) => {
    // Copy the crash image so cleanup of the simulated old process cannot write into the restored run.
    const crashImage = fs.mkdtempSync(path.join(os.tmpdir(), 'web-lifecycle-crash-'));
    cleanups.push(async () => {
      fs.rmSync(crashImage, { recursive: true, force: true });
    });
    fs.cpSync(root, crashImage, { recursive: true });
    const storage = new WebStorage(crashImage);
    writeTail?.(storage);
    return new WebJobs(new Runner(), { concurrency: 1, queueLimit: 8 }, { storage });
  };

  it('recovers the durable events before recording an interrupted run', async () => {
    const { service, storage } = setup('research');
    const id = service.create('alice');
    await settle();
    const run = storage.getRun('alice', id)!;
    const next = {
      sequence: run.events.at(-1)!.sequence + 1,
      at: new Date().toISOString(),
      type: 'evaluation_started',
      message: 'The event reached disk before the run summary.',
    };
    const jobs = restart(storage.root!, crash => {
      crash.saveRecord(['owners', mathDigest('alice'), 'runs', id, 'events', `${next.sequence}.json`], next, true);
      expect(crash.getRun('alice', id)?.events).toEqual(run.events);
    });
    const recovered = jobs.get('alice', id)!;
    expect(recovered).toMatchObject({ status: 'error', phase: 'interrupted' });
    expect(recovered.events.slice(-2)).toEqual([
      next,
      expect.objectContaining({ sequence: next.sequence + 1, type: 'interrupted' }),
    ]);
    expect(jobs.storage.listEvents('alice', id)).toEqual(recovered.events);
    await jobs.close();
  });

  const frame = (webRunId: string, solverRunId: string, sequence: number): WebObservation => {
    const snapshot = {
      schema: 'theoremos.run-observation.v1' as const,
      runId: solverRunId,
      stateDigest: mathDigest(`${solverRunId}:${sequence}`),
      resultDigest: null,
    };
    return {
      schema: 'theorem-os.web-observation.v1',
      webRunId,
      solverRunId,
      sequence,
      observedAt: new Date().toISOString(),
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

  it.each([false, true])(
    'recovers the latest durable observation from the current solver attempt (new round: %s)',
    async newRound => {
      const { service, storage, runner } = setup('research');
      const id = service.create('alice');
      await settle();
      runner.reportResearch!({ type: 'observation', observation: frame(id, 'first-solver', 1) });
      if (newRound)
        runner.reportResearch!({
          type: 'library_restart',
          previousSolverRunId: 'first-solver',
          solverRunId: 'next-solver',
          round: 1,
        });
      const solverRunId = newRound ? 'next-solver' : 'first-solver';
      const latest = frame(id, solverRunId, 2);
      expect(storage.getRun('alice', id)?.observation?.sequence).toBe(newRound ? undefined : 1);
      const jobs = restart(storage.root!, crash => {
        crash.saveObservation('alice', latest);
        fs.writeFileSync(
          path.join(crash.ownerDirectory('alice')!, 'runs', id, 'observations', '3.json'),
          '{"sequence":',
        );
      });
      expect(jobs.get('alice', id)).toMatchObject({
        phase: 'interrupted',
        observation: latest,
        solverAttempt: { solverRunId, round: Number(newRound), sequence: 2 },
      });
      expect(jobs.storage.getRun('alice', id)?.observation).toEqual(latest);
      expect(jobs.storage.getObservation('alice', id)).toEqual(latest);
      expect(jobs.storage.listObservations('alice', id).map(item => item.sequence)).toEqual([1, 2]);
      await jobs.close();
    },
  );

  it('keeps the observation empty after a library restart until the new solver has produced one', async () => {
    const { service, storage, runner } = setup('research');
    const id = service.create('alice');
    await settle();
    runner.reportResearch!({ type: 'observation', observation: frame(id, 'previous-solver', 1) });
    runner.reportResearch!({
      type: 'library_restart',
      previousSolverRunId: 'previous-solver',
      solverRunId: 'new-solver',
      round: 1,
    });
    const jobs = restart(storage.root!);
    expect(jobs.get('alice', id)?.solverAttempt).toEqual({ solverRunId: 'new-solver', round: 1, sequence: 1 });
    expect(jobs.get('alice', id)?.observation).toBeUndefined();
    await jobs.close();
  });

  it('preserves the immutable observation when recovering a run with a legacy duplicate receipt', async () => {
    const { service, storage } = setup('research');
    const id = service.create('alice');
    await settle();
    const run = storage.getRun('alice', id)!;
    const original = frame(id, 'legacy-solver', 1);
    const taskVersion = mathDigest('legacy-goal');
    const taskCheck = {
      id: 'task-check',
      taskId: 'goal',
      taskVersion,
      commit: 'a'.repeat(40),
      sourceDigest: mathDigest(proof),
      environmentDigest: mathDigest('environment'),
      record: { passed: false, statementHash: taskVersion, leanStatementHash: taskVersion },
    };
    const legacy = {
      ...original,
      checks: [taskCheck, { ...taskCheck, record: { ...taskCheck.record, originalProblemPassed: false } }],
    };
    storage.saveRun('alice', { ...run, observation: legacy });
    const file = (store: WebStorage) => path.join(store.ownerDirectory('alice')!, 'runs', id, 'observations', '1.json');
    const jobs = restart(storage.root!);
    expect(jobs.get('alice', id)).toMatchObject({ phase: 'interrupted', observation: { checks: [taskCheck] } });
    expect(fs.readFileSync(file(jobs.storage), 'utf8')).toBe(fs.readFileSync(file(storage), 'utf8'));
    await jobs.close();
  });

  it('makes durable actions available to AgentActivity before the summary debounce has elapsed', async () => {
    const { service, storage, runner } = setup('research');
    const id = service.create('alice');
    await settle();
    const action = {
      workerId: 'lead',
      itemId: 'saved',
      phase: 'completed',
      kind: 'message',
      status: 'done',
      text: 'Already on disk',
    } as const;
    runner.reportResearch!({ type: 'action', action });
    expect(storage.getRun('alice', id)?.actions).toBeUndefined();
    const jobs = restart(storage.root!);
    const run = jobs.get('alice', id)!;
    expect(run).toMatchObject({ phase: 'interrupted', actions: { count: 1 } });
    const activity = new AgentActivity(async <T>(url: string) => {
      expect(url).toBe(`/api/runs/${id}/actions?after=0`);
      return { actions: jobs.storage.listActionsAfter('alice', id, 0, 500), dropped: 0 } as T;
    });
    activity.sync(run);
    await settle();
    expect(activity.records(run).actions).toEqual([expect.objectContaining(action)]);
    await jobs.close();
  });

  it.each([false, true])(
    'preserves saved Lean acceptance across restart (finished event durable: %s)',
    async eventWritten => {
      const { service, storage, runner } = setup('research');
      const id = service.create('alice');
      await settle();
      runner.calls[0]!.late(); // Deliberately leave the runner in cleanup.
      const run = storage.getRun('alice', id)!;
      expect(run).toMatchObject({ status: 'running', result: { status: 'evaluated_passed', proof } });
      const jobs = restart(
        storage.root!,
        eventWritten
          ? crash => {
              const sequence = run.events.at(-1)!.sequence + 1;
              crash.saveRecord(
                ['owners', mathDigest('alice'), 'runs', id, 'events', `${sequence}.json`],
                { sequence, at: run.updatedAt, type: 'finished', message: '完整原题通过独立 Lean 验收' },
                true,
              );
            }
          : undefined,
      );
      const recovered = jobs.get('alice', id)!;
      expect(isAcceptedRun(recovered)).toBe(true);
      expect(recovered).toMatchObject({ status: 'completed', phase: 'evaluated_passed', result: run.result });
      expect(recovered.finishedAt).toBe(run.updatedAt);
      expect(jobs.storage.listEvents('alice', id).filter(event => event.type === 'finished')).toHaveLength(1);
      expect(recovered.events.some(event => event.type === 'interrupted')).toBe(false);
      await jobs.close();
    },
  );
});

it('starts with committed sessions when an interrupted session write leaves a temporary file', async () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'web-session-crash-'));
  cleanups.push(async () => {
    fs.rmSync(root, { recursive: true, force: true });
  });
  const storage = new WebStorage(root);
  const session = { id: 'alice', csrf: 'fixture', touchedAt: Date.now() };
  storage.saveSession(session);
  fs.writeFileSync(path.join(root, 'sessions', `${mathDigest(session.id)}.json.${crypto.randomUUID()}.tmp`), '');
  const service = createWebService({ ...readWebConfig({}), dataRoot: root, staticRoot: root }, new Runner(), {
    sample: null,
  });
  try {
    expect(service.storage.listSessions()).toEqual([session]);
  } finally {
    await service.close();
  }
});

describe.each<Kind>(['research', 'formalization', 'explanation'])(
  '%s lifecycle with failed terminal persistence',
  kind => {
    it('stops its worker instead of throwing out of an asynchronous message callback when persistence fails', async () => {
      const { service, storage, runner } = setup(kind);
      service.create('alice');
      await settle();
      const save = failSave(kind, storage, () => {
        throw new Error(`disk unavailable ${KEY}`);
      });
      expect(() => runner.calls[0]!.late()).not.toThrow();
      expect(runner.calls[0]!.signal.aborted).toBe(true);
      await settle();
      expect(runner.calls[0]!.input.apiKey).toBe('');
      expect(service.counts()).toEqual({ running: 0, queued: 0 });
      save.mockRestore();
      const next = service.create('bob');
      await settle();
      expect(runner.calls).toHaveLength(2);
      if (kind !== 'explanation') expect(runner.calls[1]!.id).toBe(next);
      expect(runner.calls[1]!.id).not.toBe(runner.calls[0]!.id);
      expect(runner.calls[1]!.signal.aborted).toBe(false);
      const saved = fs
        .readdirSync(storage.root!, { recursive: true })
        .filter(file => String(file).endsWith('.json'))
        .map(file => fs.readFileSync(path.join(storage.root!, String(file)), 'utf8'))
        .join('\n');
      expect(saved).not.toContain(KEY);
    });

    it('aborts a cancelled worker and frees its slot even when saving cancellation fails', async () => {
      const { service, storage, runner } = setup(kind);
      const id = service.create('alice');
      service.create('bob');
      await settle();
      const save = failSave(kind, storage, value => {
        if (JSON.stringify(value).includes('"status":"cancelled"')) throw new Error('disk unavailable');
      });
      expect(() => service.cancel('alice', id)).toThrow('disk unavailable');
      expect(runner.calls[0]!.signal.aborted).toBe(true);
      await settle();
      expect(runner.calls[0]!.input.apiKey).toBe('');
      expect(runner.calls).toHaveLength(2);
      expect(service.counts()).toMatchObject({ running: 1, queued: 0 });
      save.mockRestore();
      service.forget('alice');
      storage.deleteOwner('alice');
      runner.calls[0]!.late();
      expect(fs.existsSync(storage.ownerDirectory('alice')!)).toBe(false);
    });

    it('closes every running and queued job despite failed interruption saves', async () => {
      const { service, storage, runner } = setup(kind, 2);
      service.create('alice');
      service.create('bob');
      service.create('carol');
      await settle();
      const save = failSave(kind, storage, () => {
        throw new Error('disk unavailable');
      });
      await expect(service.close()).rejects.toThrow('disk unavailable');
      expect(runner.calls).toHaveLength(2);
      expect(runner.calls.every(call => call.signal.aborted && call.input.apiKey === '')).toBe(true);
      expect(service.counts()).toEqual({ running: 0, queued: 0 });
      save.mockRestore();
      expect(() => service.create('dave')).toThrow('服务正在停止');
    });

    it('forgets an owner without saving terminal state and ignores late output after deletion', async () => {
      const { service, storage, runner } = setup(kind);
      service.create('alice');
      service.create('bob');
      await settle();
      const save = failSave(kind, storage, () => {
        throw new Error('disk unavailable');
      });
      expect(() => service.forget('alice')).not.toThrow();
      storage.deleteOwner('alice');
      expect(runner.calls[0]!.signal.aborted).toBe(true);
      save.mockRestore();
      await settle();
      expect(runner.calls[0]!.input.apiKey).toBe('');
      expect(runner.calls).toHaveLength(2);
      const lateSave = failSave(kind, storage, () => {
        throw new Error('late output attempted to save');
      });
      runner.calls[0]!.late();
      await settle();
      expect(lateSave).not.toHaveBeenCalled();
      expect(fs.existsSync(storage.ownerDirectory('alice')!)).toBe(false);
      expect(service.counts()).toMatchObject({ running: 1, queued: 0 });
    });

    it('marks the last disk checkpoint interrupted on restart and accepts fresh work after a failed shutdown save', async () => {
      const { service, storage } = setup(kind);
      service.create('alice');
      await settle();
      const save = failSave(kind, storage, () => {
        throw new Error('disk unavailable');
      });
      await expect(service.close()).rejects.toThrow('disk unavailable');
      save.mockRestore();
      const restarted = setup(kind, 1, storage.root!);
      const records = fs
        .readdirSync(storage.root!, { recursive: true })
        .filter(file => /(?:run|record)\.json$/u.test(String(file)))
        .map(file => fs.readFileSync(path.join(storage.root!, String(file)), 'utf8'))
        .join('\n');
      expect(records).toContain('interrupted');
      expect(records).not.toContain(KEY);
      expect(restarted.service.counts()).toEqual({ running: 0, queued: 0 });
      await settle();
      expect(restarted.runner.calls).toHaveLength(0);
      restarted.service.create('bob');
      await settle();
      expect(restarted.runner.calls).toHaveLength(1);
      expect(restarted.runner.calls[0]!.signal.aborted).toBe(false);
      expect(restarted.runner.calls[0]!.input.apiKey).toBe(KEY);
    });
  },
);

it('reports a failed run deletion while still stopping its worker and ignoring its late writes', async () => {
  const { service, storage, runner } = setup('research', 2);
  const id = service.create('alice');
  service.create('alice');
  await settle();
  vi.spyOn(storage, 'deleteRun').mockImplementationOnce(() => {
    throw new Error('delete unavailable');
  });
  expect(() => service.forget('alice')).toThrow('delete unavailable');
  await settle();
  expect(runner.calls).toHaveLength(2);
  expect(runner.calls.every(call => call.signal.aborted && call.input.apiKey === '')).toBe(true);
  expect(service.counts()).toEqual({ running: 0, queued: 0 });
  expect(storage.getRun('alice', id)).toBeTruthy();
  const save = vi.spyOn(storage, 'saveRun');
  runner.calls[0]!.late();
  await settle();
  expect(save).not.toHaveBeenCalled();
});

describe.each<Kind>(['research', 'formalization'])('%s asynchronous persistence failure', kind => {
  it('recovers the slot when saving its running state fails before invoking the worker', async () => {
    const { service, storage, runner } = setup(kind);
    let failed = false;
    failSave(kind, storage, value => {
      if (!failed && JSON.stringify(value).includes('"status":"running"')) {
        failed = true;
        throw new Error('disk unavailable');
      }
    });
    service.create('alice');
    const next = service.create('bob');
    await settle();
    expect(failed).toBe(true);
    expect(runner.calls).toHaveLength(1);
    expect(runner.calls[0]!.id).toBe(next);
    expect(service.counts()).toMatchObject({ running: 1, queued: 0 });
  });

  it('releases credentials and accepts fresh work when a worker error and its terminal saves fail', async () => {
    const { service, storage, runner } = setup(kind);
    service.create('alice');
    await settle();
    const save = failSave(kind, storage, value => {
      if (JSON.stringify(value).includes('"status":"error"')) throw new Error('disk unavailable');
    });
    runner.calls[0]!.fail(new Error(`fixture_worker_failed ${KEY}`));
    await settle();
    expect(runner.calls[0]!.input.apiKey).toBe('');
    expect(service.counts()).toEqual({ running: 0, queued: 0 });
    save.mockRestore();
    const next = service.create('bob');
    await settle();
    expect(runner.calls).toHaveLength(2);
    expect(runner.calls[1]!.id).toBe(next);
    expect(runner.calls[1]!.signal.aborted).toBe(false);
  });
});

it.each(['before', 'after'] as const)(
  'never starts a rejected formalization when its initial record fails %s saving',
  async when => {
    const { service, storage, runner } = setup('formalization');
    service.create('carol');
    await settle();
    const persist = storage.saveRecord.bind(storage);
    const save = vi.spyOn(storage, 'saveRecord').mockImplementationOnce((where, value, immutable) => {
      if (when === 'after') persist(where, value, immutable);
      throw new Error('disk unavailable');
    });
    expect(() => service.create('alice')).toThrow('disk unavailable');
    save.mockRestore();
    runner.calls[0]!.end();
    await settle();
    expect(runner.calls).toHaveLength(1);
    expect(service.counts()).toEqual({ running: 0, queued: 0 });
    const next = service.create('alice');
    await settle();
    expect(runner.calls).toHaveLength(2);
    expect(runner.calls[1]!.id).toBe(next);
    expect(runner.calls[1]!.input.apiKey).toBe(KEY);
  },
);

it('can retry cancelling a stored formalization after its worker stopped during a failed cancellation save', async () => {
  const { service, storage, runner } = setup('formalization');
  const id = service.create('alice');
  await settle();
  const save = vi.spyOn(storage, 'saveRecord').mockImplementation(() => {
    throw new Error('disk unavailable');
  });
  expect(() => service.cancel('alice', id)).toThrow('disk unavailable');
  await settle();
  expect(runner.calls[0]!.signal.aborted).toBe(true);
  expect(runner.calls[0]!.input.apiKey).toBe('');
  expect(service.counts()).toEqual({ running: 0, queued: 0 });
  save.mockRestore();
  expect(service.cancel('alice', id)).toMatchObject({ status: 'cancelled' });
  const record = JSON.parse(
    fs.readFileSync(path.join(storage.ownerDirectory('alice')!, 'formalizations', id, 'record.json'), 'utf8'),
  );
  expect(record.formalization.status).toBe('cancelled');
  expect(runner.calls).toHaveLength(1);
});

it('reports a web shutdown failure only after every manager and server socket has finished closing', async () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'web-lifecycle-service-')),
    runner = new Runner();
  runner.delayAbort.add('explanation');
  const config = { ...readWebConfig({}), dataRoot: path.join(root, 'data'), staticRoot: root };
  const service = createWebService(config, runner, { sample: null });
  cleanups.push(async () => {
    vi.restoreAllMocks();
    for (const call of runner.calls) call.end();
    await service.close();
    fs.rmSync(root, { recursive: true, force: true });
  });
  await new Promise<void>(resolve => service.server.listen(0, '127.0.0.1', resolve));
  service.jobs.create('research-owner', { ...input }, provider);
  service.formalizations.create(
    'formal-owner',
    { original: 'Prove True.', environment: 'standard', effort: 'max', apiKey: KEY },
    provider,
    'fixture',
  );
  const run = approvedRun();
  service.storage.saveRun('explain-owner', run);
  service.explanations.create('explain-owner', run, {
    target: 't',
    language: 'zh',
    apiKey: KEY,
    provider,
    model: 'fixture',
    effort: 'max',
  });
  await settle();
  expect(runner.calls).toHaveLength(3);
  vi.spyOn(service.storage, 'saveRecord').mockImplementation(() => {
    throw new Error('disk unavailable');
  });
  let finished = false;
  const closing = service.close().then(
    () => {
      finished = true;
      return undefined;
    },
    error => {
      finished = true;
      return error;
    },
  );
  await new Promise(resolve => setTimeout(resolve, 60));
  expect(runner.calls.every(call => call.signal.aborted && call.input.apiKey === '')).toBe(true);
  expect(service.explanations.counts()).toMatchObject({ running: 1 });
  expect(finished).toBe(false);
  for (const call of runner.calls) call.end();
  expect(await closing).toMatchObject({ message: 'disk unavailable' });
  expect(service.server.listening).toBe(false);
  expect(service.jobs.counts()).toEqual({ running: 0, queued: 0 });
  expect(service.formalizations.counts()).toEqual({ running: 0, queued: 0 });
  expect(service.explanations.counts()).toEqual({ running: 0, queued: 0 });
});
