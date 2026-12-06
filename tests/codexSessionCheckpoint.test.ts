import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createCodexMathSession, type MathAgentOptions, type MathAgentSession } from '../src/runtime/codexSession';
import { startFormalizationRelay } from '../src/runtime/formalizationRelay';
import { nativeFileWatchFixture } from './helpers/nativeFileWatchFixture';

vi.mock('../src/runtime/formalizationRelay', () => ({ startFormalizationRelay: vi.fn() }));

// This process only speaks stdio and writes disposable fixture files. It has no provider transport.
const appServer = String.raw`
const fs = require('node:fs'), path = require('node:path'), readline = require('node:readline');
const root = process.env.CODEX_HOME;
fs.writeFileSync(path.join(root, 'pid'), String(process.pid));
const send = value => process.stdout.write(JSON.stringify(value) + '\n');
const record = value => fs.appendFileSync(path.join(root, 'calls.jsonl'), JSON.stringify(value) + '\n');
let turn, startReply, interruptError, unwatchReply, lastControl;
const complete = status => send({ method: 'turn/completed', params: { threadId: 'checkpoint-thread', turn: { ...turn, status,
  ...(status === 'completed' ? { items: [{ id: 'final-' + turn.id, type: 'agentMessage', text: 'Proof draft saved.' }] } : {}),
  ...(status === 'failed' ? { error: { message: 'Provider limit exceeded', codexErrorInfo: 'rateLimitExceeded' } } : {}) } } });
const publishPlan = id => send({ id, method: 'item/tool/call', params: { threadId: 'checkpoint-thread', turnId: turn.id,
  tool: 'theoremos_team', callId: id, arguments: { operation: 'publish_plan' } } });
const planAcknowledged = (call, turnId = turn.id) => send({ method: 'item/completed', params: {
  threadId: 'checkpoint-thread', turnId, item: { id: call.id, type: 'dynamicToolCall', tool: 'theoremos_team',
    arguments: { operation: 'publish_plan' }, success: call.result.success, contentItems: call.result.contentItems },
} });
setInterval(() => {
  if (!fs.existsSync(path.join(root, 'control'))) return;
  const control = fs.readFileSync(path.join(root, 'control'), 'utf8');
  if (control === lastControl) return; lastControl = control;
  if (control === 'ack-start') { startReply?.(); startReply = undefined; }
  if (control.startsWith('terminal-ack:')) {
    complete(control.slice('terminal-ack:'.length)); startReply?.(); startReply = undefined;
  }
  if (control === 'nonterminal') {
    complete('inProgress');
    send({ method: 'thread/tokenUsage/updated', params: { threadId: 'checkpoint-thread', turnId: turn.id,
      tokenUsage: { total: { totalTokens: 1 } } } });
  }
  if (control === 'complete') {
    fs.writeFileSync(path.join(root, 'proof.lean'), '-- Terminal proof\n'); complete('completed');
  }
  if (control === 'fail') complete('failed');
  if (control === 'exit-cleanly') process.exit(0);
  if (control === 'ack-unwatch') unwatchReply?.();
  if (control === 'usage-known' || control === 'usage-partial' || control === 'usage-zero')
    send({ method: 'thread/tokenUsage/updated', params: { threadId: 'checkpoint-thread', turnId: turn.id,
      tokenUsage: { total: { totalTokens: 20 }, last: control === 'usage-partial' ? {} : { inputTokens: control === 'usage-known' ? 18 : 0 } } } });
  if (control === 'interrupt-error') {
    interruptError?.(); interruptError = undefined;
    send({ method: 'thread/tokenUsage/updated', params: { threadId: 'checkpoint-thread', turnId: turn.id,
      tokenUsage: { total: { totalTokens: 1 } } } });
  }
  record({ control });
}, 5);
readline.createInterface({ input: process.stdin }).on('line', line => {
  const call = JSON.parse(line); record(call);
  const reply = result => send({ id: call.id, result });
  if (call.id === 'invalid-plan') {
    planAcknowledged(call);
    return publishPlan('pending-plan');
  }
  if (call.id === 'pending-plan') {
    planAcknowledged({ ...call, id: 'stale-plan' }, 'previous-turn');
    return planAcknowledged(call);
  }
  if (call.method === 'initialize') return reply({});
  if (call.method === 'thread/start') return reply({ thread: { id: 'checkpoint-thread' }, model: call.params.model,
    modelProvider: call.params.config.model_provider,
    reasoningEffort: call.params.config.model_reasoning_effort, approvalPolicy: 'never', activePermissionProfile: { id: 'math-worker' } });
  if (process.env.HOLD_UNWATCH) {
    if (call.method === 'fs/watch') return reply({ path: call.params.path });
    if (call.method === 'fs/unwatch') { unwatchReply = () => reply({}); return; }
  }
  if (call.method === 'thread/compact/start') {
    turn = { id: 'compact-fixture', status: 'inProgress' };
    send({ method: 'turn/started', params: { threadId: 'checkpoint-thread', turn } });
    return reply({});
  }
  if (call.method === 'turn/start') {
    turn = { id: 'remote-' + call.params.clientUserMessageId, status: 'inProgress' };
    if (process.env.HOLD_START === '1') { startReply = () => reply({ turn }); return; }
    if (call.params.clientUserMessageId === 'publish-plan') {
      reply({ turn });
      return publishPlan('invalid-plan');
    }
    return reply({ turn });
  }
  if (call.method === 'turn/steer') {
    if (process.env.HOLD_STEER === '1') return;
    return reply({ turnId: turn.id });
  }
  if (call.method === 'turn/interrupt') {
    if (process.env.REJECT_INTERRUPT) {
      if (process.env.REJECT_INTERRUPT === 'after-terminal') complete('interrupted');
      interruptError = () => send({ id: call.id, error: { code: -32600, message: 'Turn is no longer running' } });
      return;
    }
    if (process.env.HOLD_COMPLETION !== '1') complete('interrupted');
    return reply({});
  }
});
`;

describe('Codex checkpoint turn settlement', () => {
  let root: string, fixtureRoot: string, options: MathAgentOptions, session: MathAgentSession | undefined;
  const calls = () =>
    fs.existsSync(path.join(fixtureRoot, 'calls.jsonl'))
      ? fs
          .readFileSync(path.join(fixtureRoot, 'calls.jsonl'), 'utf8')
          .trim()
          .split('\n')
          .map(line => JSON.parse(line))
      : [];
  const control = (value: string) => fs.writeFileSync(path.join(fixtureRoot, 'control'), value);
  const alive = () => {
    try {
      process.kill(Number(fs.readFileSync(path.join(fixtureRoot, 'pid'), 'utf8')), 0);
      return true;
    } catch {
      return false;
    }
  };
  beforeEach(() => {
    root = fs.mkdtempSync(path.join(os.tmpdir(), 'codex-checkpoint-'));
    fixtureRoot = root;
    const executable = path.join(root, 'fake-codex');
    fs.writeFileSync(executable, '#!' + process.execPath + '\n' + nativeFileWatchFixture + appServer, { mode: 0o700 });
    fs.writeFileSync(path.join(root, 'proof.lean'), '-- Mutable proof\n');
    options = {
      executable,
      profile: root,
      workspace: root,
      model: 'fixture-model',
      effort: 'high',
      instructions: 'Offline checkpoint fixture.',
      environment: { PATH: process.env.PATH },
      onUsage: vi.fn(),
    };
  });
  afterEach(async () => {
    await session?.close();
    session = undefined;
    vi.restoreAllMocks();
    vi.mocked(startFormalizationRelay).mockReset();
    fs.rmSync(root, { recursive: true, force: true });
  });

  it('stops a direct planning turn after Codex acknowledges the current plan pending approval', async () => {
    const workspace = path.join(root, 'workspace');
    const profile = path.join(root, 'profile');
    const home = path.join(root, 'home');
    for (const directory of [workspace, profile, home]) fs.mkdirSync(directory);
    const account = os.userInfo();
    vi.spyOn(os, 'homedir').mockReturnValue(home);
    vi.spyOn(os, 'userInfo').mockReturnValue({ ...account, homedir: home });
    let lastCompletedItem: unknown;
    const checkpointedAfter: unknown[] = [];
    const requestGate: NonNullable<MathAgentOptions['requestGate']> = () => ({ allowed: true, settle: () => {} });
    requestGate.checkpoint = () => {
      checkpointedAfter.push(lastCompletedItem);
      return true;
    };
    session = await createCodexMathSession({
      ...options,
      workspace,
      profile,
      environment: { HOME: home, PATH: '/usr/bin:/bin' },
      isolateProcess: true,
      readOnlyWorkspace: true,
      requestGate,
      onItem: (event, item) => {
        if (event === 'completed') lastCompletedItem = item.id;
      },
      tools: {
        definitions: [
          { name: 'theoremos_team', description: 'Publish a plan for approval', inputSchema: { type: 'object' } },
        ],
        call: async (_tool, _args, { callId }) =>
          callId === 'invalid-plan' ? { ok: false, error: 'Invalid plan.' } : { ok: true, status: 'pending' },
      },
    });
    expect(await session.run('Publish the plan.', 'publish-plan', workspace, () => {})).toBe('checkpoint');
    expect(checkpointedAfter).toEqual(['stale-plan']);
    expect(await session.stopForFreeze!()).toMatchObject({ status: 'stopped' });
  });

  const relayFixture = (readKey = () => 'only-a-test-capability') => {
    fixtureRoot = path.join(root, 'runtime');
    fs.writeFileSync(
      path.join(root, 'config.toml'),
      'model_provider = "sub2api"\n[model_providers.sub2api]\nbase_url = "http://127.0.0.1:1/v1"\n',
    );
    const close = vi.fn(async () => {});
    vi.mocked(startFormalizationRelay).mockResolvedValue({
      baseUrl: 'http://127.0.0.1:1/v1',
      get apiKey() {
        return readKey();
      },
      close,
    } as Awaited<ReturnType<typeof startFormalizationRelay>>);
    return close;
  };

  it('closes the loopback relay when transport setup fails during startup', async () => {
    const close = relayFixture(() => {
      throw new Error('fixture_relay_key_unavailable');
    });
    await expect(
      createCodexMathSession({
        ...options,
        requestGate: () => ({ allowed: true, settle() {} }),
      }),
    ).rejects.toThrow('fixture_relay_key_unavailable');
    expect(startFormalizationRelay).toHaveBeenCalledOnce();
    expect(close).toHaveBeenCalledOnce();
    expect(calls()).toEqual([]);
  });

  it('waits for a naturally completed turn’s relay receipt without interrupting the settled turn', async () => {
    relayFixture();
    const settle = vi.fn();
    session = await createCodexMathSession({
      ...options,
      turnTimeoutMs: 30_000,
      requestGate: () => ({ allowed: true, settle }),
    });
    const realSetTimeout = globalThis.setTimeout;
    const clear = vi.spyOn(globalThis, 'clearTimeout');
    let hardTimer: NodeJS.Timeout | undefined;
    let draining = false;
    vi.spyOn(globalThis, 'setTimeout').mockImplementation(((callback: () => void, ms: number) => {
      const timer = realSetTimeout(callback, ms);
      if (ms > 9_990 && ms <= 10_000) draining = true;
      if (ms > 29_990 && ms <= 30_000) hardTimer = timer;
      return timer;
    }) as typeof setTimeout);
    const started = vi.fn();
    const resolved = vi.fn();
    const running = session.run('wait', 'relay-receipt', root, started).then(resolved);
    void running.catch(() => {});
    await expect.poll(() => started.mock.calls.length).toBe(1);
    const admission = vi.mocked(startFormalizationRelay).mock.calls[0]![0].requestGate!();
    if (!admission.allowed) throw new Error('fixture_relay_request_denied');
    control('complete');
    await expect.poll(() => draining || resolved.mock.calls.length > 0).toBe(true);
    expect(hardTimer).toBeDefined();
    expect(clear).toHaveBeenCalledWith(hardTimer);
    expect(resolved).not.toHaveBeenCalled();
    expect(calls().some(call => call.method === 'turn/interrupt')).toBe(false);
    const receipt = { complete: true, outcome: 'completed' as const, usage: { totalTokens: 20 } };
    admission.settle(receipt);
    await running;
    expect(settle).toHaveBeenCalledWith(receipt);
    expect(resolved).toHaveBeenCalledWith('completed');
  });

  it('applies the hard turn deadline while turn/start is still pending', async () => {
    session = await createCodexMathSession({
      ...options,
      turnTimeoutMs: 100,
      environment: { ...options.environment, HOLD_START: '1' },
    });
    await expect(session.run('wait', 'stalled-start', root, vi.fn())).rejects.toThrow('math_codex_turn_timeout');
    expect(calls().some(call => call.method === 'turn/start')).toBe(true);
    expect(alive()).toBe(false);
  });

  it('uses the shutdown deadline when an explicit interrupt is acknowledged without completion', async () => {
    session = await createCodexMathSession({
      ...options,
      environment: { ...options.environment, HOLD_COMPLETION: '1' },
    });
    const realSetTimeout = globalThis.setTimeout;
    let expire: (() => void) | undefined;
    vi.spyOn(globalThis, 'setTimeout').mockImplementation(((callback: () => void, ms: number) => {
      const timer = realSetTimeout(callback, ms);
      if (ms > 9_990 && ms <= 10_000)
        expire = () => {
          clearTimeout(timer);
          callback();
        };
      return timer;
    }) as typeof setTimeout);
    const started = vi.fn();
    const running = expect(session.run('wait', 'no-terminal', root, started)).rejects.toThrow(
      'math_codex_transport_closed',
    );
    await expect.poll(() => started.mock.calls.length).toBe(1);
    await session.interrupt();
    expect(expire).toBeTypeOf('function');
    expire!();
    await running;
    expect(await session.stopForFreeze!()).toMatchObject({ status: 'stopped' });
  });

  it('cancels an unanswered interrupt RPC when its turn settles, keeping the next turn alive', async () => {
    session = await createCodexMathSession({
      ...options,
      environment: { ...options.environment, REJECT_INTERRUPT: 'after-terminal' },
    });
    const realSetTimeout = globalThis.setTimeout;
    const clear = vi.spyOn(globalThis, 'clearTimeout');
    let rpcTimer: NodeJS.Timeout | undefined;
    let expire: (() => void) | undefined;
    vi.spyOn(globalThis, 'setTimeout').mockImplementation(((callback: () => void, ms: number) => {
      const timer = realSetTimeout(callback, ms);
      if (ms === 120_000) {
        rpcTimer = timer;
        expire = callback;
      }
      return timer;
    }) as typeof setTimeout);
    const started = vi.fn();
    const first = session.run('wait', 'first', root, started);
    void first.catch(() => {});
    await expect.poll(() => started.mock.calls.length).toBe(1);
    const interrupt = session.interrupt();
    const expiredInterrupt = expire!;
    const interruptTimer = rpcTimer;
    expect(await first).toBe('interrupted');
    expect(clear).toHaveBeenCalledWith(interruptTimer);
    await interrupt;
    const second = session.run('continue', 'second', root, started);
    void second.catch(() => {});
    await expect.poll(() => started.mock.calls.length).toBe(2);
    expiredInterrupt();
    control('complete');
    expect(await second).toBe('completed');
    expect(alive()).toBe(true);
  });

  it('interrupts active host compaction using its confirmed remote turn id', async () => {
    session = await createCodexMathSession(options);
    const started = vi.fn();
    const compacting = session.compact!(started);
    void compacting.catch(() => {});
    await expect.poll(() => started.mock.calls).toEqual([['compact-fixture']]);
    await session.interrupt();
    await expect(compacting).rejects.toThrow('math_codex_compaction_interrupted');
    expect(calls().filter(call => call.method === 'turn/interrupt')).toEqual([
      expect.objectContaining({ params: { threadId: 'checkpoint-thread', turnId: 'compact-fixture' } }),
    ]);
  });

  it('retains completed response evidence when another run overlaps final cleanup', async () => {
    fs.writeFileSync(options.executable, '#!' + process.execPath + '\n' + appServer, { mode: 0o700 });
    session = await createCodexMathSession({
      ...options,
      environment: { ...options.environment, HOLD_UNWATCH: '1' },
      completedOutput: { file: path.join(root, 'absent.json'), validate() {} },
    });
    const started = vi.fn();
    const running = session.run('wait', 'first', root, started);
    void running.catch(() => {});
    await expect.poll(() => started.mock.calls.length).toBe(1);
    control('complete');
    await expect.poll(() => calls().some(call => call.method === 'fs/unwatch')).toBe(true);
    const evidence = { turnId: 'remote-first', text: 'Proof draft saved.' };
    expect(session.lastCompletedResponse).toEqual(evidence);
    await expect(session.run('overlap', 'overlap', root, vi.fn())).rejects.toThrow('math_codex_turn_already_running');
    expect(session.lastCompletedResponse).toEqual(evidence);
    control('ack-unwatch');
    expect(await running).toBe('completed');
  });

  it.each([true, false])('retains provider failure evidence after shutdown (requested close: %s)', async requested => {
    session = await createCodexMathSession(options);
    const started = vi.fn();
    const running = session.run('wait', 'provider-failure', root, started);
    await expect.poll(() => started.mock.calls.length).toBe(1);
    control('fail');
    expect(await running).toBe('failed');
    if (!requested) {
      control('exit-cleanly');
      await expect.poll(alive).toBe(false);
    }
    await session.close();
    expect(session.lastError).toBe('Provider limit exceeded');
    expect(session.lastFailureDiagnostic).toMatchObject({ code: 'rateLimitExceeded' });
  });

  it('preserves last input tokens when a partial usage frame omits them', async () => {
    session = await createCodexMathSession(options);
    const started = vi.fn();
    const running = session.run('wait', 'partial-usage', root, started);
    await expect.poll(() => started.mock.calls.length).toBe(1);
    expect(session.lastInputTokens).toBeUndefined();
    for (const [index, [frame, tokens]] of [
      ['usage-known', 18],
      ['usage-partial', 18],
      ['usage-zero', 0],
    ].entries()) {
      control(String(frame));
      await expect.poll(() => vi.mocked(options.onUsage).mock.calls.length).toBe(index + 1);
      expect(session.lastInputTokens).toBe(tokens);
    }
    control('complete');
    expect(await running).toBe('completed');
  });

  it('delivers an explicit stop requested before turn/start acknowledgement to the confirmed remote turn', async () => {
    session = await createCodexMathSession({ ...options, environment: { ...options.environment, HOLD_START: '1' } });
    const started = vi.fn();
    const running = session.run('wait', 'pending-start', root, started);
    void running.catch(() => {});
    await expect.poll(() => calls().some(call => call.method === 'turn/start')).toBe(true);
    await session.interrupt();
    await expect(session.notify!('Late reminder', { waitForRequest: false })).rejects.toThrow(
      'math_codex_notification_turn_settled',
    );
    expect(await session.stopForFreeze!()).toEqual({ status: 'unconfirmed', reason: 'turn-not-settled' });
    control('ack-start');
    await expect
      .poll(() => calls().filter(call => call.method === 'turn/interrupt'), { timeout: 1000 })
      .toEqual([
        expect.objectContaining({ params: { threadId: 'checkpoint-thread', turnId: 'remote-pending-start' } }),
      ]);
    expect(await running).toBe('interrupted');
    expect(started).toHaveBeenCalledExactlyOnceWith('remote-pending-start');
    expect(calls().some(call => call.method === 'turn/steer')).toBe(false);
  });

  it.each(['completed', 'interrupted'] as const)(
    'settles an early %s turn before replaying a pending stop',
    async status => {
      session = await createCodexMathSession({ ...options, environment: { ...options.environment, HOLD_START: '1' } });
      let stop: Promise<void> | undefined;
      const running = session.run('wait', 'already-terminal', root, () => {
        stop = session!.interrupt();
        void stop.catch(() => {});
      });
      void running.catch(() => {});
      await expect.poll(() => calls().some(call => call.method === 'turn/start')).toBe(true);
      await session.interrupt();
      control('terminal-ack:' + status);
      expect(await running).toBe(status);
      await stop;
      expect(calls().some(call => call.method === 'turn/interrupt')).toBe(false);
      await expect(session.notify!('Stale notice', { waitForRequest: false })).rejects.toThrow(
        'math_codex_notification_turn_settled',
      );
    },
  );

  it('interrupts once when onStarted cancels the confirmed turn', async () => {
    session = await createCodexMathSession(options);
    expect(
      await session.run('wait', 'cancel-at-start', root, () => {
        void session!.interrupt().catch(() => {});
      }),
    ).toBe('interrupted');
    expect(calls().filter(call => call.method === 'turn/interrupt')).toHaveLength(1);
  });

  it.each(['before-ack', 'after-ack'] as const)(
    'keeps a nonterminal completion %s unsettled until the writer actually completes',
    async timing => {
      session = await createCodexMathSession({
        ...options,
        environment: { ...options.environment, ...(timing === 'before-ack' ? { HOLD_START: '1' } : {}) },
      });
      const started = vi.fn();
      let result: unknown;
      const running = session.run('wait', 'nonterminal', root, started).then(
        value => {
          result = value;
        },
        error => {
          result = error;
        },
      );
      await expect.poll(() => calls().some(call => call.method === 'turn/start')).toBe(true);
      if (timing === 'after-ack') await expect.poll(() => started.mock.calls.length).toBe(1);
      control('nonterminal');
      await expect.poll(() => (options.onUsage as ReturnType<typeof vi.fn>).mock.calls.length).toBe(1);
      if (timing === 'before-ack') {
        control('ack-start');
        await expect.poll(() => started.mock.calls.length).toBe(1);
      }
      await new Promise<void>(resolve => setImmediate(resolve));
      expect(result).toBeUndefined();
      expect(await session.stopForFreeze!()).toEqual({ status: 'unconfirmed', reason: 'turn-not-settled' });
      expect(alive()).toBe(true);
      control('complete');
      await running;
      expect(result).toBe('completed');
      expect(fs.readFileSync(path.join(root, 'proof.lean'), 'utf8')).toBe('-- Terminal proof\n');
    },
  );

  it('cancels an unacknowledged notice and keeps an acknowledged interrupt unsettled through close', async () => {
    session = await createCodexMathSession({
      ...options,
      environment: { ...options.environment, HOLD_STEER: '1', HOLD_COMPLETION: '1' },
    });
    const started = vi.fn();
    let result: unknown;
    const running = session.run('wait', 'closing', root, started).then(
      value => {
        result = value;
      },
      error => {
        result = error;
      },
    );
    await expect.poll(() => started.mock.calls.length).toBe(1);
    const notice = session.notify!('Save proof notes');
    void notice.catch(() => {});
    await expect.poll(() => calls().some(call => call.method === 'turn/steer')).toBe(true);
    await session.interrupt();
    await expect(notice).rejects.toThrow('math_codex_notification_turn_settled');
    expect(result).toBeUndefined();
    expect(await session.stopForFreeze!()).toEqual({ status: 'unconfirmed', reason: 'turn-not-settled' });
    await session.close();
    await running;
    expect(result).toBeInstanceOf(Error);
    expect(alive()).toBe(false);
    expect(calls().filter(call => call.method === 'turn/steer')).toHaveLength(1);
  });

  it.each(['checkpoint', 'submission'] as const)(
    'keeps the next turn alive when an old %s interrupt is rejected after its terminal event',
    async trigger => {
      const file = path.join(root, 'OUTPUT.json');
      if (trigger === 'submission') fs.writeFileSync(file, '{"approved":true}');
      session = await createCodexMathSession({
        ...options,
        environment: { ...options.environment, REJECT_INTERRUPT: 'after-terminal' },
        ...(trigger === 'checkpoint'
          ? { turnTimeoutMs: 1000 }
          : {
              completedOutput: { file, validate: () => {} },
            }),
      });
      expect(await session.run('wait', 'old-' + trigger, root, () => {})).toBe(
        trigger === 'checkpoint' ? 'checkpoint' : 'submitted',
      );
      fs.rmSync(file, { force: true });
      const started = vi.fn();
      let result: unknown;
      const running = session.run('continue proof', 'after-' + trigger, root, started).then(
        value => {
          result = value;
        },
        error => {
          result = error;
        },
      );
      await expect.poll(() => started.mock.calls.length).toBe(1);
      control('interrupt-error');
      await expect.poll(() => (options.onUsage as ReturnType<typeof vi.fn>).mock.calls.length).toBe(1);
      expect(result).toBeUndefined();
      expect(alive()).toBe(true);
      expect(session.lastError).toBeUndefined();
      await session.notify!('Continue the current proof', { waitForRequest: false });
      control('complete');
      await running;
      expect(result).toBe('completed');
      expect(calls().filter(call => call.method === 'turn/interrupt')).toHaveLength(1);
      expect(
        calls()
          .filter(call => call.method === 'turn/steer')
          .map(call => call.params.expectedTurnId),
      ).toEqual(['remote-after-' + trigger]);
    },
  );

  it('stops the current writer when its submission interrupt fails without a terminal event', async () => {
    const file = path.join(root, 'OUTPUT.json');
    fs.writeFileSync(file, '{"approved":true}');
    session = await createCodexMathSession({
      ...options,
      environment: { ...options.environment, REJECT_INTERRUPT: 'before-terminal' },
      completedOutput: { file, validate: () => {} },
    });
    let result: unknown;
    const running = session
      .run('submit', 'unsettled-error', root, () => {})
      .then(
        value => {
          result = value;
        },
        error => {
          result = error;
        },
      );
    await expect.poll(() => calls().some(call => call.method === 'turn/interrupt')).toBe(true);
    control('interrupt-error');
    await running;
    expect(result).toBeInstanceOf(Error);
    expect(alive()).toBe(false);
    await expect(session.run('retry', 'after-unsettled-error', root, () => {})).rejects.toThrow(
      'math_codex_transport_closed',
    );
  });
});
