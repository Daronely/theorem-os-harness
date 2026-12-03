import './helpers/nativeReferenceAddon';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createCodexMathSession } from '../src/runtime/codexSession';
import type { MathAgentOptions, MathAgentSession } from '../src/runtime/agentSession';
import type { NativeAgentControlOptions } from '../src/runtime/nativeAgentControl';
import { nativeAgentControlModelCatalog } from '../src/runtime/nativeAgentControl';
import { readMathAgentSkill } from '../src/runtime/agentSkills';
import { deferred } from './helpers/async';
import { stopProofWriter } from '../src/solver/proofWriter';

const fixture = String.raw`
const fs = require('node:fs'), path = require('node:path'), readline = require('node:readline');
const directory = process.env.CODEX_HOME;
const send = value => process.stdout.write(JSON.stringify(value) + '\n');
let start, settings, threadId, counter = 0, handoffTurn;
const handoffOperation = process.env.TEAM_HANDOFF_FIXTURE;
const handoffCall = id => send({id,method:'item/tool/call',params:{threadId,turnId:handoffTurn.id,
  tool:'theoremos_team',callId:id,arguments:{operation:handoffOperation}}});
const handoffComplete = (id, result, turnId = handoffTurn.id) =>
  send({method:'item/completed',params:{threadId,turnId,item:{id,type:'dynamicToolCall',
    tool:'theoremos_team',arguments:{operation:handoffOperation},success:result.success,contentItems:result.contentItems}}});
const host = (operation, id, extra = {}) => send({id,method:'theoremos/agentControl/request',params:{version:1,
  sessionId:'root-id',threadId,operationId:'operation-'+id,operation,payload:{threadId,sessionId:'root-id',...extra}}});
readline.createInterface({input:process.stdin}).on('line', line => {
  const call = JSON.parse(line);
  fs.appendFileSync(path.join(directory,'calls.jsonl'), JSON.stringify(call)+'\n');
  const reply = result => send({id:call.id,result});
  if (call.id === 'invalid-team-tool') {
    handoffComplete(call.id, call.result);
    return handoffCall('team-tool');
  }
  if (call.id === 'team-tool') {
    handoffComplete('stale-tool', call.result, 'previous-turn');
    handoffComplete(call.id, call.result);
    return;
  }
  if (call.id === 'attach') {
    fs.writeFileSync(path.join(directory,'attach.json'), JSON.stringify(call));
    const turns = process.env.LONG_RESUME_HISTORY && !settings.excludeTurns
      ? [{id:'old-turn', items:[{type:'agentMessage', text:'x'.repeat(8 * 1024 * 1024)}]}] : [];
    return send({id:start.id,result:{thread:{id:threadId,turns},model:settings.model,approvalPolicy:'never',
      reasoningEffort:settings.config.model_reasoning_effort,
      activePermissionProfile:start.params.bootstrap ? null : {id:'math-worker'},
      agentControl:{sessionId:'root-id',agent:{threadId},configSnapshot:{model:settings.model,
        fullAccess:Boolean(process.env.BAD_CHILD_PERMISSIONS),permissionProfile:{type:'managed'}}}}});
  }
  if (call.method === 'initialize') return reply({});
  if (call.method === 'theoremos/agentControl/capabilities') return reply({version:process.env.BAD_BACKEND ? 2 : 1,
    backend:'theoremos-host',nativeTools:true,isolatedChildBootstrap:true});
  if (call.method === 'skills/list') return reply({data:[{cwd:call.params.cwds[0],errors:[],skills:[{
    name:'pinned-fixture',path:process.env.FIXTURE_SKILL_PATH,enabled:true}]}]});
  if (['thread/start','thread/resume','theoremos/agentControl/start'].includes(call.method)) {
    start = call; settings = call.params.thread || call.params.resume || call.params;
    threadId = settings.threadId || call.params.bootstrap?.threadId || 'root-id';
    fs.writeFileSync(path.join(directory,'backend-env.json'),JSON.stringify({enabled:process.env.THEOREMOS_HOST_AGENT_CONTROL}));
    if (process.env.THEOREMOS_HOST_AGENT_CONTROL === '1') return host('attach','attach');
    return reply({thread:{id:threadId},model:settings.model,approvalPolicy:'never',
      reasoningEffort:settings.config.model_reasoning_effort,activePermissionProfile:{id:'math-worker'}});
  }
  if (call.method === 'thread/compact/start') {
    const turn = { id:'compact-turn',status:'inProgress' };
    host('admitTurn','compact-admit',{turnId:turn.id});
    send({method:'turn/started',params:{threadId,turn}});
    send({method:'item/completed',params:{threadId,turnId:turn.id,item:{id:'summary',type:'contextCompaction'}}});
    send({method:'turn/completed',params:{threadId,turn:{...turn,status:'completed'}}});
    host('turnFinished','compact-finished',{outcome:{threadId,turnId:turn.id,status:{completed:null}}});
    host('releaseTurn','compact-release',{turnId:turn.id});
    return reply({});
  }
  if (['turn/start','theoremos/agentControl/input'].includes(call.method)) {
    const turn = {id:'native-turn-'+ ++counter,status:'inProgress'};
    const native = process.env.THEOREMOS_HOST_AGENT_CONTROL === '1';
    if (native) host('admitTurn','admit-'+counter,{turnId:turn.id});
    if (handoffOperation) {
      handoffTurn = turn;
      reply({threadId,submissionId:turn.id,turn,accepted:true});
      return handoffCall('invalid-team-tool');
    }
    if (process.env.HOLD_HOST_CALLBACK) host('recordUsage','usage');
    send({method:'item/completed',params:{threadId,turnId:turn.id,item:{id:'answer',type:'agentMessage',text:'Research saved.'}}});
    send({method:'turn/completed',params:{threadId,turn:{...turn,status:'completed'}}});
    if (native) setImmediate(() => {
      host('turnFinished','finished-'+counter,{outcome:{threadId,turnId:turn.id,status:{completed:'Research saved.'}}});
      host('releaseTurn','released-'+counter,{turnId:turn.id});
    });
    return reply({threadId,submissionId:turn.id,turn,accepted:true});
  }
  if (call.method === 'turn/interrupt' && handoffTurn) {
    reply({});
    send({method:'turn/completed',params:{threadId,turn:{...handoffTurn,status:'interrupted'}}});
    return host('releaseTurn','release-handoff',{turnId:handoffTurn.id});
  }
  if (call.method === 'theoremos/agentControl/update') return reply({acceptedSequence:call.params.sequence});
});
`;

describe('native AgentControl stdio integration without model calls', () => {
  let directory: string, options: MathAgentOptions, session: MathAgentSession | undefined;
  let host: NativeAgentControlOptions;
  const calls = () =>
    fs
      .readFileSync(path.join(directory, 'calls.jsonl'), 'utf8')
      .trim()
      .split('\n')
      .map(line => JSON.parse(line));

  beforeEach(() => {
    directory = fs.mkdtempSync(path.join(os.tmpdir(), 'native-agent-control-'));
    const home = path.join(directory, 'home');
    fs.mkdirSync(home);
    // The harness checks both HOME and the operating system account's home when building its masks.
    const account = os.userInfo();
    vi.spyOn(os, 'homedir').mockReturnValue(home);
    vi.spyOn(os, 'userInfo').mockReturnValue({ ...account, homedir: home });
    const executable = path.join(directory, 'codex-fixture');
    fs.writeFileSync(executable, `#!${process.execPath}\n${fixture}`, { mode: 0o700 });
    host = {
      request: vi.fn(async request => ({
        result: { sessionId: request.sessionId, ...(request.operation === 'admitTurn' ? { admitted: true } : {}) },
      })),
    };
    options = {
      executable,
      profile: directory,
      workspace: directory,
      model: 'fixture-model',
      effort: 'high',
      instructions: 'Frozen proof role.',
      environment: { HOME: home, PATH: '/usr/bin:/bin' },
      onUsage: vi.fn(),
    };
  });

  afterEach(async () => {
    await session?.close();
    session = undefined;
    vi.restoreAllMocks();
    fs.rmSync(directory, { recursive: true, force: true });
  });

  it.each([
    ['publish_plan', { status: 'pending' }],
    ['submit', { status: 'pending-writer-stop' }],
    ['submit_helpers', { status: 'pending-writer-stop' }],
    ['yield', { status: 'pending-writer-stop' }],
    ['finish', { status: 'pending-writer-stop' }],
    ['adopt', { adoption: { targetId: 'lead', status: 'queued' } }],
  ])('stops a direct provider after the current %s is accepted and acknowledged', async (operation, accepted) => {
    const workspace = path.join(directory, 'workspace'),
      profile = path.join(directory, 'profile');
    fs.mkdirSync(workspace);
    fs.mkdirSync(profile);
    let latestCompletedItem: unknown;
    const checkpointedAfter: unknown[] = [];
    const requestGate: NonNullable<MathAgentOptions['requestGate']> = () => ({ allowed: true, settle: () => {} });
    requestGate.checkpoint = () => {
      checkpointedAfter.push(latestCompletedItem);
      return true;
    };
    session = await createCodexMathSession({
      ...options,
      workspace,
      profile,
      isolateProcess: true,
      readOnlyWorkspace: operation === 'publish_plan',
      nativeAgentControl: host,
      requestGate,
      turnTimeoutMs: 1000,
      onItem: (event, item) => {
        if (event === 'completed') latestCompletedItem = item.id;
      },
      tools: {
        definitions: [{ name: 'theoremos_team', description: 'Schedule a handoff', inputSchema: { type: 'object' } }],
        call: async (_tool, _args, { callId }) =>
          callId === 'invalid-team-tool'
            ? { ok: false, error: 'Reject the invalid handoff.' }
            : { ok: true, ...accepted },
      },
      environment: { ...options.environment, TEAM_HANDOFF_FIXTURE: operation },
    });
    expect(session.usageSource).toBe('native-thread-totals');
    expect(await session.run('Schedule a handoff.', 'task', workspace, () => {})).toBe('checkpoint');
    expect(checkpointedAfter).toEqual(['stale-tool']);
    expect(await session.stopForFreeze!()).toMatchObject({ status: 'stopped' });
    const rpc = fs
      .readFileSync(path.join(profile, 'calls.jsonl'), 'utf8')
      .trim()
      .split('\n')
      .map(line => JSON.parse(line));
    expect(rpc.find(call => call.id === 'invalid-team-tool')?.result.success).toBe(true);
    expect(rpc.findIndex(call => call.id === 'team-tool')).toBeLessThan(
      rpc.findIndex(call => call.method === 'turn/interrupt'),
    );
  });

  it('dispatches factory attach before thread startup returns and enables actual native tools explicitly', async () => {
    session = await createCodexMathSession({ ...options, nativeAgentControl: host });
    expect(host.request).toHaveBeenCalledWith(
      expect.objectContaining({ operation: 'attach', threadId: 'root-id', operationId: 'operation-attach' }),
      expect.any(Object),
      expect.objectContaining({ signal: expect.any(AbortSignal) }),
    );
    expect(session.nativeAgentControl?.info).toEqual(expect.objectContaining({ sessionId: 'root-id' }));
    const start = calls().find(call => call.method === 'thread/start').params;
    expect(start.config).toMatchObject({
      'features.multi_agent': true,
      'features.multi_agent_v2': {
        enabled: true,
        root_agent_usage_hint_text: '',
        subagent_usage_hint_text: '',
        multi_agent_mode_hint_text: expect.stringContaining('You are the Lead of an explicitly requested flat team.'),
      },
      'features.defer_mailbox_preemption': true,
      'skills.include_instructions': false,
      'agents.enabled': true,
    });
    expect(session.nativeConfiguration).toEqual({
      source: 'thread-start-overrides',
      overrides: {
        includeSkillInstructions: false,
        deferMailboxPreemption: true,
        rootAgentUsageHintText: '',
        subagentUsageHintText: '',
        multiAgentModeHintText: start.config['features.multi_agent_v2'].multi_agent_mode_hint_text,
      },
    });
    expect(start.dynamicTools).toBeUndefined();
    expect(
      await session.nativeAgentControl!.update({ sessionId: 'root-id', threadId: session.threadId, sequence: 4 }),
    ).toEqual({ acceptedSequence: 4 });
    expect(await session.run('Work from the fixed source.', 'task', directory, () => {})).toBe('completed');
    expect((await session.stopForFreeze!()).status).toBe('stopped');
  });

  it('creates an idle child then starts its attributed input only with run observers installed', async () => {
    const bootstrap = {
      version: 1,
      sessionId: 'root-id',
      threadId: 'child-id',
      source: { subagent: {} },
      hostOverrides: { developerInstructions: 'Parent role.', inheritedOption: 'preserve' },
    };
    const initialInput = {
      author: '/root',
      input: { kind: 'message', message: { kind: 'plaintext', text: 'Investigate this gap.' }, mode: 'triggerTurn' },
      startOptions: { parentTurnId: 'parent-turn' },
    };
    const definition = { name: 'child_tool', description: 'Child tool', inputSchema: { type: 'object' } };
    session = await createCodexMathSession({
      ...options,
      tools: { definitions: [definition], call: vi.fn() },
      nativeAgentControl: { ...host, bootstrap, initialInput },
    });
    expect(calls().some(call => call.method === 'theoremos/agentControl/input')).toBe(false);
    const start = calls().find(call => call.method === 'theoremos/agentControl/start').params;
    expect(start.bootstrap).toMatchObject({
      ...bootstrap,
      hostOverrides: { inheritedOption: 'preserve', developerInstructions: start.thread.developerInstructions },
    });
    expect(start.thread.developerInstructions).toContain(options.instructions);
    expect(start.thread.dynamicTools).toEqual([{ type: 'function', ...definition }]);
    expect(start.bootstrap.hostOverrides.dynamicTools).toEqual(start.thread.dynamicTools);
    expect(start.thread).toMatchObject({ cwd: directory, model: 'fixture-model' });
    const onStarted = vi.fn();
    expect(await session.run('Host proof context.', 'task', directory, onStarted)).toBe('completed');
    expect(onStarted).toHaveBeenCalledWith('native-turn-1');
    expect(session.lastCompletedResponse).toEqual({ turnId: 'native-turn-1', text: 'Research saved.' });
    const input = calls().find(call => call.method === 'theoremos/agentControl/input').params;
    expect(input).toMatchObject({
      ...initialInput,
      version: 1,
      threadId: 'child-id',
      contextItems: [{ role: 'user', content: [{ type: 'input_text', text: 'Host proof context.' }] }],
    });
    expect(calls().some(call => call.method === 'turn/start')).toBe(false);
    expect(await session.run('Continue from saved work.', 'next', directory, () => {})).toBe('completed');
    const next = calls()
      .filter(call => call.method === 'theoremos/agentControl/input')
      .at(-1).params;
    expect(next).toEqual({
      version: 1,
      threadId: 'child-id',
      author: '/root',
      startOptions: {},
      input: { kind: 'userInput', items: [{ type: 'text', text: 'Continue from saved work.', text_elements: [] }] },
    });
  });

  it.each(['root', 'resumed-root', 'child', 'resumed-child'] as const)(
    'preserves explicit pinned skill dispatch with the global catalog suppressed (%s)',
    async mode => {
      const isLead = mode === 'root' || mode === 'resumed-root';
      const skillDirectory = path.join(directory, '.agents', 'skills', 'pinned-fixture');
      fs.mkdirSync(skillDirectory, { recursive: true });
      const skillPath = path.join(skillDirectory, 'SKILL.md');
      fs.writeFileSync(
        skillPath,
        '---\nname: pinned-fixture\ndescription: Fixed mathematical fixture instructions.\n---\nUse the pinned fixture contract.\n',
      );
      const bootstrap = { version: 1, sessionId: 'root-id', threadId: 'child-id', source: { subagent: {} } };
      const initialInput = {
        author: '/root',
        input: { kind: 'message', mode: 'triggerTurn', message: { kind: 'plaintext', text: 'Assigned fixture.' } },
        startOptions: {},
      };
      session = await createCodexMathSession({
        ...options,
        environment: { ...options.environment, FIXTURE_SKILL_PATH: skillPath },
        skills: [readMathAgentSkill(skillPath)],
        ...(mode.startsWith('resumed-') ? { threadId: isLead ? 'root-id' : 'child-id' } : {}),
        nativeAgentControl: { ...host, ...(isLead ? {} : { bootstrap, initialInput }) },
      });
      expect(await session.run('Read the fixed proof context.', 'task', directory, () => {})).toBe('completed');
      const starts = ['thread/start', 'thread/resume', 'theoremos/agentControl/start'];
      const dispatch = calls().filter(call => call.method === 'skills/list' || starts.includes(call.method));
      const startMethod = !isLead ? 'theoremos/agentControl/start' : mode === 'root' ? 'thread/start' : 'thread/resume';
      expect(dispatch.map(call => call.method)).toEqual(['skills/list', startMethod]);
      const started = dispatch[1].params;
      const settings = started.thread ?? started.resume ?? started;
      expect(settings.config['skills.include_instructions']).toBe(false);
      const delegation = settings.config['features.multi_agent_v2'].multi_agent_mode_hint_text;
      expect(delegation).toContain(
        isLead
          ? 'You are the Lead of an explicitly requested flat team.'
          : 'You are a member of an explicitly requested flat team.',
      );
      if (!isLead) {
        expect(delegation).toContain('Do not spawn sub-agents');
        expect(delegation).not.toContain('Proactively delegate');
      } else {
        expect(delegation).toContain('Follow the pinned Lead charter');
        expect(delegation).toContain('Only Lead dispatches or interrupts members');
      }
      const input = calls().find(call => ['turn/start', 'theoremos/agentControl/input'].includes(call.method)).params;
      if (isLead) expect(input.input).toContainEqual({ type: 'skill', name: 'pinned-fixture', path: skillPath });
      else expect(input.contextItems[0].content[0].text).toContain(JSON.stringify(skillPath));
    },
  );

  it('rejects an incompatible executable before dispatching a thread', async () => {
    await expect(
      createCodexMathSession({
        ...options,
        environment: { ...options.environment, BAD_BACKEND: '1' },
        nativeAgentControl: host,
      }),
    ).rejects.toThrow('math_native_agent_control_backend_required');
    expect(calls().some(call => call.method === 'thread/start')).toBe(false);
    expect(host.request).not.toHaveBeenCalled();
  });

  it('requires the native child to report its actual restricted permission intersection', async () => {
    const bound = vi.fn();
    await expect(
      createCodexMathSession({
        ...options,
        environment: { ...options.environment, BAD_CHILD_PERMISSIONS: '1' },
        nativeAgentControl: { ...host, bound, bootstrap: { version: 1, sessionId: 'root-id', threadId: 'child-id' } },
      }),
    ).rejects.toThrow('math_codex_sandbox_profile_mismatch');
    expect(bound).not.toHaveBeenCalled();
    expect(calls().some(call => call.method === 'theoremos/agentControl/input')).toBe(false);
  });

  it('rejects a child bound to a different parent session before dispatching an input', async () => {
    await expect(
      createCodexMathSession({
        ...options,
        nativeAgentControl: { ...host, bootstrap: { version: 1, sessionId: 'other-parent', threadId: 'child-id' } },
      }),
    ).rejects.toThrow('math_native_agent_control_child_binding_mismatch');
    expect(calls().some(call => call.method === 'theoremos/agentControl/input')).toBe(false);
  });

  it('registers the captured child identity before cold resume without replaying fork history', async () => {
    const bootstrap = { version: 1, sessionId: 'root-id', threadId: 'saved-child', initialHistory: 'parent-fork' };
    session = await createCodexMathSession({
      ...options,
      threadId: 'saved-child',
      tools: { definitions: [], call: vi.fn() },
      environment: { ...options.environment, LONG_RESUME_HISTORY: '1' },
      nativeAgentControl: {
        ...host,
        bootstrap,
        initialInput: {
          author: '/root',
          input: {
            kind: 'message',
            mode: 'triggerTurn',
            message: { kind: 'plaintext', text: 'Continue the saved child.' },
          },
          startOptions: {},
        },
      },
    });
    const start = calls().find(call => call.method === 'theoremos/agentControl/start').params;
    expect(start.bootstrap).toMatchObject(bootstrap);
    expect(start.resume).toMatchObject({ threadId: 'saved-child', excludeTurns: true });
    expect(start.resume.dynamicTools).toBeUndefined();
    expect(start.bootstrap.hostOverrides.dynamicTools).toEqual([]);
    expect(start.thread).toBeUndefined();
    expect(calls().some(call => call.method === 'thread/resume')).toBe(false);
    expect(await session.run('Current source and feedback.', 'task', directory, () => {})).toBe('completed');
  });

  it('resumes the Lead when the stored history exceeds the stdio frame limit', async () => {
    session = await createCodexMathSession({
      ...options,
      threadId: 'root-id',
      nativeAgentControl: host,
      environment: { ...options.environment, LONG_RESUME_HISTORY: '1' },
    });
    expect(session.threadId).toBe('root-id');
    expect(await session.run('Continue the saved proof.', 'task', directory, () => {})).toBe('completed');
  });

  it('keeps resume usage replay for a direct provider with a budget gate', async () => {
    session = await createCodexMathSession({
      ...options,
      threadId: 'root-id',
      nativeAgentControl: host,
      requestGate: () => ({ allowed: true, settle: () => {} }),
    });
    const resume = calls().find(call => call.method === 'thread/resume').params;
    expect(resume.excludeTurns).toBeUndefined();
    expect(session.usageSource).toBe('native-thread-totals');
  });

  it('resumes a budget-gated Lead from metadata once its replayed history exceeds the stdio frame limit', async () => {
    session = await createCodexMathSession({
      ...options,
      threadId: 'root-id',
      nativeAgentControl: host,
      requestGate: () => ({ allowed: true, settle: () => {} }),
      environment: { ...options.environment, LONG_RESUME_HISTORY: '1' },
    });
    const resumes = calls()
      .filter(call => call.method === 'thread/resume')
      .map(call => call.params.excludeTurns);
    expect(resumes).toEqual([undefined, true]);
    expect(session.threadId).toBe('root-id');
    expect(session.usageSource).toBe('native-thread-totals');
    expect(await session.run('Continue the saved proof.', 'task', directory, () => {})).toBe('completed');
  });

  it('keeps native compaction open until the completed maintenance turn releases the writer', async () => {
    const release = deferred<void>(),
      reachedRelease = deferred<void>();
    session = await createCodexMathSession({
      ...options,
      nativeAgentControl: {
        request: async request => {
          if (request.operation === 'releaseTurn' && request.payload.turnId === 'compact-turn') {
            reachedRelease.resolve();
            await release.promise;
          }
          return { result: { admitted: request.operation === 'admitTurn' } };
        },
      },
    });
    let settled = false;
    const compact = session.compact!().then(() => {
      settled = true;
    });
    try {
      await reachedRelease.promise;
      expect(settled).toBe(false);
      await expect(session.run('Too early.', 'task', directory, () => {})).rejects.toThrow(
        'math_codex_turn_already_running',
      );
    } finally {
      release.resolve();
      await compact;
    }
    expect(await session.run('Use the compacted context.', 'task', directory, () => {})).toBe('completed');
  });

  it('does not activate a backend through inherited process environment', async () => {
    session = await createCodexMathSession({
      ...options,
      environment: { ...options.environment, THEOREMOS_HOST_AGENT_CONTROL: '1' },
    });
    expect(session.nativeAgentControl).toBeUndefined();
    expect(calls().some(call => call.method === 'theoremos/agentControl/capabilities')).toBe(false);
    const start = calls().find(call => call.method === 'thread/start').params;
    expect(start.config).not.toHaveProperty('features.multi_agent_v2');
    expect(session.nativeConfiguration?.overrides).not.toHaveProperty('multiAgentModeHintText');
    expect(JSON.parse(fs.readFileSync(path.join(directory, 'backend-env.json'), 'utf8'))).toEqual({});
  });

  it('withholds freeze confirmation until host callbacks settle, and cancels them on writer shutdown', async () => {
    const cancelled = vi.fn();
    host = {
      request: async (request, _connection, { signal }) => {
        if (request.operation === 'recordUsage')
          await new Promise<void>(resolve =>
            signal.addEventListener(
              'abort',
              () => {
                cancelled();
                resolve();
              },
              { once: true },
            ),
          );
        return { result: { sessionId: request.sessionId } };
      },
    };
    session = await createCodexMathSession({
      ...options,
      nativeAgentControl: host,
      environment: { ...options.environment, HOLD_HOST_CALLBACK: '1' },
    });
    expect(await session.run('Finish with a pending lifecycle report.', 'task', directory, () => {})).toBe('completed');
    expect(await session.stopForFreeze!()).toEqual({ status: 'unconfirmed', reason: 'turn-not-settled' });
    await session.close();
    expect(cancelled).toHaveBeenCalledOnce();
    expect((await session.stopForFreeze!()).status).toBe('stopped');
  });

  it('lets the proof writer freeze once shutdown cancels a host callback left by the turn', async () => {
    host = {
      request: async (request, _connection, { signal }) => {
        if (request.operation === 'recordUsage')
          await new Promise<void>(resolve => signal.addEventListener('abort', () => resolve(), { once: true }));
        return { result: { sessionId: request.sessionId } };
      },
    };
    session = await createCodexMathSession({
      ...options,
      nativeAgentControl: host,
      environment: { ...options.environment, HOLD_HOST_CALLBACK: '1' },
    });
    expect(await session.run('Finish with a pending lifecycle report.', 'task', directory, () => {})).toBe('completed');
    const record: { writerStopUnconfirmed?: { at: number; reason: string } } = {};
    const events: string[] = [],
      current = session;
    await stopProofWriter({
      session: current,
      record,
      workerId: 'lead',
      close: () => current.close(),
      save: () => {},
      deferred: reason => events.push('deferred:' + reason),
      confirmed: reason => events.push('confirmed:' + reason),
    });
    expect(events).toEqual(['deferred:turn-not-settled', 'confirmed:turn-not-settled']);
    expect(record.writerStopUnconfirmed).toBeUndefined();
  });

  it('confirms a closed writer while cancelled compaction is still unwinding', async () => {
    const reachedRelease = deferred<void>(),
      shutdownStarted = deferred<void>(),
      release = deferred<void>();
    session = await createCodexMathSession({
      ...options,
      nativeAgentControl: {
        request: async (request, _connection, { signal }) => {
          if (request.operation === 'releaseTurn' && request.payload.turnId === 'compact-turn') {
            signal.addEventListener('abort', () => shutdownStarted.resolve(), { once: true });
            reachedRelease.resolve();
            await release.promise;
          }
          return { result: { admitted: request.operation === 'admitTurn' } };
        },
      },
    });
    const current = session,
      compact = current.compact!().catch((error: unknown) => error);
    await reachedRelease.promise;
    const record: { writerStopUnconfirmed?: { at: number; reason: string } } = {};
    const confirmed = vi.fn();
    const freezing = stopProofWriter({
      session: current,
      record,
      workerId: 'lead',
      close: () => current.close(),
      save: () => {},
      deferred: () => {},
      confirmed,
    });
    try {
      await shutdownStarted.promise;
      expect(record.writerStopUnconfirmed?.reason).toBe('turn-not-settled');
      expect(confirmed).not.toHaveBeenCalled();
    } finally {
      release.resolve();
      await freezing;
    }
    expect(confirmed).toHaveBeenCalledWith('turn-not-settled');
    expect(record.writerStopUnconfirmed).toBeUndefined();
    expect(await compact).toBeInstanceOf(Error);
  });

  it('waits for the native terminal handoff and guard release before reporting a completed writer', async () => {
    let release!: () => void, entered!: () => void;
    const blocked = new Promise<void>(resolve => {
      release = resolve;
    });
    const releasing = new Promise<void>(resolve => {
      entered = resolve;
    });
    const request = host.request;
    host = {
      request: async (...args) => {
        if (args[0].operation === 'releaseTurn') {
          entered();
          await blocked;
        }
        return request(...args);
      },
    };
    session = await createCodexMathSession({ ...options, nativeAgentControl: host });
    let completed = false;
    const run = session
      .run('Save the final research result.', 'task', directory, () => {})
      .then(result => {
        completed = true;
        return result;
      });
    await releasing;
    await new Promise<void>(resolve => setImmediate(resolve));
    try {
      expect(completed).toBe(false);
    } finally {
      release();
    }
    expect(await run).toBe('completed');
    expect((await session.stopForFreeze!()).status).toBe('stopped');
  });

  it('projects only the selected model capability without changing provider catalog bytes', () => {
    const file = path.join(directory, 'models.json');
    const source = JSON.stringify({
      models: [
        { slug: 'fixture-model', multi_agent_version: null, custom: 'retained' },
        { slug: 'other', multi_agent_version: null },
      ],
    });
    fs.writeFileSync(file, source);
    const projected = nativeAgentControlModelCatalog(file, 'fixture-model', path.join(directory, 'runtime'));
    expect(fs.readFileSync(file, 'utf8')).toBe(source);
    expect(JSON.parse(fs.readFileSync(projected, 'utf8'))).toEqual({
      models: [
        { slug: 'fixture-model', multi_agent_version: 'v2', custom: 'retained' },
        { slug: 'other', multi_agent_version: null },
      ],
    });
    expect(() => nativeAgentControlModelCatalog(file, 'missing', path.join(directory, 'runtime'))).toThrow(
      'math_native_agent_control_model_missing',
    );
  });
});
