import assert from 'node:assert/strict';
import { execFile, spawn } from 'node:child_process';
import fs from 'node:fs';
import { createHash } from 'node:crypto';
import { nativeFileWatchFixture } from '../tests/helpers/nativeFileWatchFixture';
import http from 'node:http';
import { once } from 'node:events';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { promisify } from 'node:util';
import { bootstrapLocalExample, LOCAL_EXAMPLE_PROOF } from '../src/math/localExample';
import { bootstrapLeanTask } from '../src/math/leanTask';
import { readSolverProblem } from '../src/solver/problem';
import { MATH_BUILD_INPUTS } from '../src/math/mathBuildManifest';
import { readSolverRunState } from '../src/solver/archive';

const exec = promisify(execFile);
const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const binary = path.resolve(process.env.THEOREMOS_TEST_CLI ?? path.join(root, 'target/release/theorem-os'));
const directory = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'native-startup-')));
const source = path.join(directory, 'source');
const profile = path.join(directory, 'profile');
const task = path.join(directory, 'task.md');
const fixtureHome = path.join(directory, 'home');
const elan = process.env.ELAN_HOME || path.join(os.homedir(), '.elan');
const env = {
  PATH: path.join(directory, 'bin') + ':/usr/bin:/bin',
  HOME: fixtureHome,
  ELAN_HOME: elan,
  CODEX_HOME: profile,
  TMPDIR: directory,
  DEEPSCIENTIST_MATH_ENV_FILE: path.join(directory, 'no.env'),
};
let status = 200;
const requests: string[] = [];
const server = http.createServer((req, res) => {
  requests.push(req.method + ' ' + req.url);
  res.writeHead(req.method === 'HEAD' && req.url === '/v1/models' ? status : 404);
  res.end();
});
const json = (file: string) => JSON.parse(fs.readFileSync(file, 'utf8'));
try {
  await new Promise<void>(resolve => server.listen(0, '127.0.0.1', resolve));
  const address = server.address();
  assert(address && typeof address !== 'string');
  fs.mkdirSync(fixtureHome);
  fs.mkdirSync(path.join(directory, 'bin'));
  fs.symlinkSync(process.execPath, path.join(directory, 'bin', 'bun'));
  fs.mkdirSync(profile);
  fs.writeFileSync(
    path.join(profile, 'config.toml'),
    'model_provider = "offline_fixture"\n[model_providers.offline_fixture]\nbase_url = "http://127.0.0.1:' +
      address.port +
      '/v1"\n',
  );
  fs.mkdirSync(source);
  for (const name of new Set([...MATH_BUILD_INPUTS.map(f => f.split('/')[0]), 'src', 'resources', 'skills'])) {
    fs.cpSync(path.join(root, name), path.join(source, name), { recursive: true });
  }
  fs.symlinkSync(path.join(root, 'node_modules'), path.join(source, 'node_modules'), 'dir');
  const addon = path.resolve(
    process.env.THEOREMOS_TEST_PROCESS_ADDON ?? path.join(root, 'target/release/libtheoremos_process.so'),
  );
  const cacheFixture = path.join(source, 'src/solver/tacticBatteryFailureCache.ts');
  const cacheDeclaration = 'declare const __THEOREMOS_TEST_TACTIC_BATTERY_CACHE_ROOT__: string | undefined;';
  const cacheSource = fs.readFileSync(cacheFixture, 'utf8');
  assert(cacheSource.includes(cacheDeclaration));
  fs.writeFileSync(
    cacheFixture,
    cacheSource.replace(
      cacheDeclaration,
      'const __THEOREMOS_TEST_TACTIC_BATTERY_CACHE_ROOT__ = ' +
        JSON.stringify(path.join(directory, 'tactic-cache')) +
        ';',
    ),
  );
  const build = await exec(
    process.execPath,
    ['scripts/build.ts', '--state-root', directory, '--native-process', addon],
    { cwd: source },
  );
  const manifest: string = JSON.parse(build.stdout).buildManifestRef;
  fs.writeFileSync(task, 'Prepare the public tutorial.');
  const hosted = path.join(source, 'scripts/mathematics/runMathProof.ts');
  for (const first of ['native', 'hosted']) {
    const workspace = path.join(directory, first, 'workspace');
    const receipt = bootstrapLocalExample(workspace);
    const output = path.join(directory, first, 'result.json');
    const runDir = output + '.runtime';
    const worktree = path.join(runDir, 'worktree');
    const stateFile = path.join(runDir, 'state.json');
    const args = [
      '--workers',
      '1',
      '--startup-only',
      '--workspace',
      workspace,
      '--output',
      output,
      '--task-file',
      task,
      '--build-manifest',
      manifest,
    ];
    const start = (mode: string, ...extra: string[]) =>
      exec(mode === 'native' ? binary : process.execPath, [mode === 'native' ? 'run' : hosted, ...args, ...extra], {
        cwd: source,
        env,
      });
    const created = await start(first);
    const events = created.stdout
      .trim()
      .split('\n')
      .map(s => JSON.parse(s));
    assert.deepEqual(
      events.map(e => e.event),
      ['ready', 'preparation_finished'],
    );
    assert(events.every(e => e.at > 0 && e.runId && e.problemReceiptDigest && e.environmentDigest));
    const state = readSolverRunState(stateFile);
    assert.equal(state.phase, 'prepared');
    assert.equal(state.turns, 0);
    assert.equal(state.worktree, worktree);
    assert.deepEqual(json(output), {
      schema: 'deepscientist.math.run.v2',
      runId: state.runId,
      problemId: receipt.contract.problemId,
      status: 'prepared',
      startup_only: true,
      evaluator: { status: 'skipped' },
      stateFile,
    });
    assert.equal((await exec('git', ['-C', worktree, 'rev-parse', 'HEAD'])).stdout.trim(), state.problem.baseCommit);
    assert.equal((await exec('git', ['-C', worktree, 'rev-parse', '--abbrev-ref', 'HEAD'])).stdout.trim(), 'HEAD');
    const evidence = [
      'environment-solver.json',
      'provider-connectivity.json',
      'toolchain-readiness.json',
      'preparation-diagnostics.json',
      'worktree/.scratch/worker-project.json',
      'worktree/' + state.problem.projectRelative + '/.lake/source-constraints.json',
      'worktree/' + state.problem.projectRelative + '/.lake/lean-diagnostics-latest.json',
    ];
    const snapshot = () => Object.fromEntries(evidence.map(f => [f, json(path.join(runDir, f))]));
    const before = snapshot();
    assert.deepEqual(before['provider-connectivity.json'], { status: 'reachable', httpStatus: 200 });
    const stateBytes = fs.readFileSync(stateFile);
    await start(first === 'native' ? 'hosted' : 'native', '--resume');
    assert.deepEqual(snapshot(), before);
    assert.deepEqual(fs.readFileSync(stateFile), stateBytes);
    await start(first, '--resume');
    assert.deepEqual(snapshot(), before);
    await assert.rejects(start('native'), /math_run_exists_use_resume/);
    const resultBytes = fs.readFileSync(output);
    await assert.rejects(start('native', '--resume', '--effort', 'max'), /math_resume_identity_changed/);
    const lock = spawn('/usr/bin/flock', [path.join(runDir, 'run.lock'), '/bin/sh', '-c', 'echo locked; read wait'], {
      stdio: ['pipe', 'pipe', 'pipe'],
    });
    try {
      await once(lock.stdout, 'data');
      await assert.rejects(start('native', '--resume'), /math_runtime_lease_busy/);
    } finally {
      const exit = once(lock, 'exit');
      lock.stdin.end();
      await exit;
    }
    const stray = path.join(worktree, 'untracked.lean');
    fs.writeFileSync(stray, '');
    await assert.rejects(start('native', '--resume'), /math_workspace_has_uncommitted_sources/);
    fs.unlinkSync(stray);
    fs.appendFileSync(path.join(receipt.projectRoot, 'Challenge.lean'), '\n-- changed');
    await assert.rejects(
      start('native', '--resume'),
      /math_tutorial_seed_changed|math_workspace_has_uncommitted_sources/,
    );
    assert.deepEqual(fs.readFileSync(stateFile), stateBytes);
    assert.deepEqual(fs.readFileSync(output), resultBytes);
  }
  for (const first of ['native', 'hosted']) {
    const workspace = path.join(directory, first + '-failed', 'workspace');
    bootstrapLocalExample(workspace);
    const output = path.join(directory, first + '-failed', 'result.json');
    const args = [
      '--startup-only',
      '--workers',
      '1',
      '--workspace',
      workspace,
      '--output',
      output,
      '--task-file',
      task,
      '--build-manifest',
      manifest,
    ];
    const run = (mode: string, ...extra: string[]) =>
      exec(mode === 'native' ? binary : process.execPath, [mode === 'native' ? 'run' : hosted, ...args, ...extra], {
        cwd: source,
        env,
      });
    status = 407;
    await assert.rejects(run(first), (e: unknown) => (e as { code: number }).code === 1);
    const failure = json(output);
    assert.equal(failure.status, 'runtime_error');
    assert.equal(failure.reason, 'math_codex_provider_unreachable');
    const failedState = fs.readFileSync(failure.stateFile);
    assert.equal(readSolverRunState(failure.stateFile).phase, 'finished');
    status = 200;
    await run(first === 'native' ? 'hosted' : 'native', '--resume');
    assert.equal(json(output).status, 'prepared');
    assert.deepEqual(fs.readFileSync(failure.stateFile), failedState);
  }
  // Resume a native archive using the production app-server driver, requesting
  // exactly one turn. The local executable never writes Lean source.
  const workspace = path.join(directory, 'session', 'workspace');
  bootstrapLocalExample(workspace);
  const output = path.join(directory, 'session', 'result.json');
  const fake = path.join(directory, 'offline-codex.cjs');
  const replay = path.join(directory, 'replay-proof.lean');
  fs.writeFileSync(replay, LOCAL_EXAMPLE_PROOF);
  fs.writeFileSync(
    fake,
    '#!' +
      process.execPath +
      '\n' +
      nativeFileWatchFixture +
      String.raw`
    const send = m => process.stdout.write(JSON.stringify(m) + '\n');
    const threadId = 'offline-fixture-thread';
    require('node:readline').createInterface({input:process.stdin}).on('line', line => {
      const {method,params,id} = JSON.parse(line);
      const reply = result => send({id,result});
      if (method === 'initialize') return reply({});
      if (method === 'thread/start') return reply({
        thread: {id:threadId}, model:params.model, modelProvider:'offline_fixture',
        reasoningEffort:params.config.model_reasoning_effort, approvalPolicy:params.approvalPolicy,
        activePermissionProfile:{id:params.config.default_permissions},
      });
      if (method === 'turn/start') {
        if (process.env.FIXTURE_REPLAY_PROOF) {
          require('node:fs').copyFileSync(process.env.FIXTURE_REPLAY_PROOF,require('node:path').join(params.cwd,'generated/addition/Submission.lean'));
        }
        const turnId = params.clientUserMessageId;
        reply({turn:{id:turnId,status:'inProgress'}});
        if (process.env.FIXTURE_TURN_READY) {
          require('node:fs').writeFileSync(process.env.FIXTURE_TURN_READY,String(process.pid));
          return;
        }
        send({method:'item/completed',params:{threadId,turnId,item:{id:'fixture-output',type:'agentMessage',text:'No proof was submitted.'}}});
        send({method:'thread/tokenUsage/updated', params:{threadId,turnId,tokenUsage:{total:{inputTokens:3,cachedInputTokens:0,outputTokens:1,reasoningOutputTokens:0,totalTokens:4}}}});
        send({method:'turn/completed',params:{threadId,turn:{id:turnId,status:'completed',items:[]}}});
      }
    });`,
    { mode: 0o700 },
  );
  const args = [
    '--workers',
    '1',
    '--workspace',
    workspace,
    '--output',
    output,
    '--task-file',
    task,
    '--build-manifest',
    manifest,
  ];
  const runOnce = (argv: string[]) =>
    exec(binary, ['run', '--codex', fake, '--max-turns', '1', '--max-run-seconds', '30', ...argv], {
      cwd: source,
      env,
      timeout: 60_000,
    });
  const incomplete = (e: unknown) => {
    const error = e as { code: number; stdout: string; stderr: string };
    assert.equal(error.code, 4, error.stdout + error.stderr);
    return true;
  };
  await exec(binary, ['run', '--startup-only', ...args], { cwd: source, env });
  await assert.rejects(runOnce(['--resume', ...args]), incomplete);
  const terminal = json(output);
  assert.equal(terminal.status, 'incomplete', JSON.stringify(terminal));
  assert.equal(terminal.turns, 1);
  assert.equal(terminal.completion_signal_valid, false);
  assert.equal(terminal.solver_ready_receipt_valid, false);
  assert.equal(terminal.usage.totalTokens, 4);
  const ended = readSolverRunState(terminal.stateFile);
  assert.equal(ended.threadId, 'offline-fixture-thread');
  assert.equal(ended.phase, 'finished');
  const freshWorkspace = path.join(directory, 'fresh-session', 'workspace');
  bootstrapLocalExample(freshWorkspace);
  const newOutput = path.join(directory, 'fresh-session', 'result.json');
  const freshArgs = args.map(arg => (arg === workspace ? freshWorkspace : arg === output ? newOutput : arg));
  await assert.rejects(runOnce(freshArgs), incomplete);
  assert.equal(json(newOutput).status, 'incomplete');
  assert.equal(json(newOutput).usage.totalTokens, 4);
  assert.equal(readSolverRunState(json(newOutput).stateFile).turns, 1);
  await assert.rejects(runOnce(['--resume', ...freshArgs]), incomplete);
  assert.equal(readSolverRunState(json(newOutput).stateFile).turns, 1);
  const proofWorkspace = path.join(directory, 'accepted', 'workspace');
  bootstrapLocalExample(proofWorkspace);
  const proofOutput = path.join(directory, 'accepted', 'result.json');
  const proofArgs = args.map(arg => (arg === workspace ? proofWorkspace : arg === output ? proofOutput : arg));
  const nativeAppServer = path.join(directory, 'independent-app-server');
  // This fixture and the native run only receive system programs and Elan. Bun is absent.
  fs.writeFileSync(
    nativeAppServer,
    String.raw`#!/usr/bin/python3
import json, os, re, shutil, subprocess, sys
if os.environ.get('FIXTURE_LOG'): sys.stderr=open(os.environ['FIXTURE_LOG'],'w', buffering=1)
def send(**frame): print(json.dumps(frame), flush=True)
for line in sys.stdin:
    msg = json.loads(line)
    method, params = msg.get('method'), msg.get('params', {})
    def reply(result): send(id=msg['id'], result=result)
    if method == 'initialize':
        assert shutil.which('bun') is None
        reply({})
    elif method in ['thread/start', 'thread/resume']:
        if method=='thread/resume': assert params['threadId']=='offline-fixture-thread'
        guide = params['developerInstructions']
        match = re.search(r"'([^']+/math\.native)' check-lean",guide)
        assert match and 'bun ' not in guide
        tool = match.group(1)
        assert os.access(tool,os.X_OK)
        assert params['config']['permissions.math-worker.filesystem'][params['cwd']] == 'write'
        assert params['config']['allow_login_shell'] is False
        reply(dict(thread={'id':'offline-fixture-thread'},model=params['model'],modelProvider='offline_fixture',
            reasoningEffort=params['config']['model_reasoning_effort'],approvalPolicy=params['approvalPolicy'],
            activePermissionProfile={'id':params['config']['default_permissions']}))
    elif method == 'turn/interrupt': reply({})
    elif method in ['fs/watch', 'fs/unwatch']: reply({'path':params.get('path','/')})
    elif method == 'turn/start':
        assert params['approvalPolicy'] == 'never' and 'sandboxPolicy' not in params
        assert params['input'][0]['type'] == 'text' and 'Original problem:' in params['input'][0]['text']
        turn = params['clientUserMessageId']
        thread = params['threadId']
        plan=os.environ.get('FIXTURE_TURNS')
        n=1
        if plan:
            with open(plan,'a+') as ledger:
                ledger.seek(0)
                n=len(ledger.read().splitlines())+1
                ledger.write(turn+'\n')
            if n>1 and os.environ.get('FIXTURE_FIRST')=='reject':
                assert 'failed host acceptance' in params['input'][0]['text']
        first=os.environ.get('FIXTURE_FIRST') if n==1 else None
        if os.environ.get('FIXTURE_REPLAY_PROOF') and not first:
            with open(os.path.join(params['cwd'],'.scratch/worker-project.json')) as f: project=json.load(f)['projectRelative']
            shutil.copyfile(os.environ['FIXTURE_REPLAY_PROOF'],os.path.join(params['cwd'],project,'Submission.lean'))
            result = subprocess.run([tool, 'check-lean', '--worktree', params['cwd'], '--file', 'Submission.lean', '--timeout-seconds','20'],capture_output=True,text=True)
            assert result.returncode == 0, (result.stdout, result.stderr)
        reply({'turn':{'id':turn,'status':'inProgress'}})
        if os.environ.get('FIXTURE_TURN_READY'):
            with open(os.environ['FIXTURE_TURN_READY'],'w') as marker: marker.write(str(os.getpid()))
            continue
        if first!='empty': send(method='item/completed',params=dict(threadId=thread,turnId=turn,item=dict(type='agentMessage',text='Offline replay ended.')))
        send(method='thread/tokenUsage/updated',params=dict(threadId=thread,turnId=turn,
            tokenUsage={'total':dict(inputTokens=3*n,cachedInputTokens=0,outputTokens=n,reasoningOutputTokens=0,totalTokens=4*n)}))
        send(method='turn/completed',params=dict(threadId=thread,turn=dict(id=turn,status='completed',items=[])))
`,
    { mode: 0o700 },
  );
  const nativeEnv = { ...env, PATH: '/usr/bin:/bin' };
  const proof = (...additional: string[]) =>
    exec(
      binary,
      ['run', '--codex', nativeAppServer, '--no-explanations', '--max-turns', '1', ...proofArgs, ...additional],
      {
        cwd: source,
        env: { ...nativeEnv, FIXTURE_REPLAY_PROOF: replay },
        timeout: 90_000,
      },
    );
  await proof();
  const accepted = json(proofOutput);
  assert.equal(accepted.status, 'evaluated_passed');
  assert.equal(accepted.evaluator.method, 'host-lean-kernel-all-targets');
  assert.equal(accepted.evaluator.verification.verification.results.length, 2);
  assert.equal(accepted.solver_ready_receipt_valid, true);
  assert.equal(accepted.completion_signal_valid, true);
  const archived = fs.readFileSync(accepted.stateFile);
  await proof('--resume');
  assert.deepEqual(fs.readFileSync(accepted.stateFile), archived);
  const toolsPin = json(path.join(path.dirname(accepted.stateFile), 'worker-tools.json'));
  assert.equal(toolsPin.sha256, createHash('sha256').update(fs.readFileSync(toolsPin.path)).digest('hex'));
  const latest = json(
    path.join(path.dirname(accepted.stateFile), 'worktree', 'generated/addition/.lake/lean-diagnostics-latest.json'),
  );
  assert.equal(latest.timedOut, false);
  assert.equal(latest.exitCode, 0);
  await exec(
    process.execPath,
    [hosted, '--codex', nativeAppServer, '--no-explanations', '--max-turns', '1', ...proofArgs, '--resume'],
    { cwd: source, env: nativeEnv },
  );
  assert.deepEqual(fs.readFileSync(accepted.stateFile), archived);
  // A prepared user task has a host-created root seed, two scoped goals and a frozen helper definition.
  const ordinaryWorkspace = path.join(directory, 'ordinary', 'workspace');
  const ordinaryOutput = path.join(directory, 'ordinary', 'result.json');
  const ordinarySource = [
    'import Std.Data.HashMap',
    'namespace User',
    'def marker : Nat := 0',
    'theorem left (n : Nat) : n + marker = n := by sorry',
    'namespace Nested',
    'theorem right (n : Nat) : marker + n = n := by sorry',
    'theorem hashMapSize (map : Std.HashMap Nat Nat) : map.size = map.size := by sorry',
    'end Nested',
    'end User',
    '',
  ].join('\n');
  const ordinaryInput = path.join(directory, 'challenge.lean');
  const ordinaryTask = path.join(directory, 'ordinary-task.md');
  fs.writeFileSync(ordinaryInput, ordinarySource);
  fs.writeFileSync(ordinaryTask, 'Prove the three stated identities.\n');
  const { stdout: ordinaryReceipt } = await exec(
    binary,
    ['bootstrap-lean-task', '--source', ordinaryInput, '--task-file', ordinaryTask, '--workspace', ordinaryWorkspace],
    { cwd: source, env: nativeEnv },
  );
  const ordinary = JSON.parse(ordinaryReceipt) as ReturnType<typeof bootstrapLeanTask>;
  assert.deepEqual(ordinary, json(path.join(ordinaryWorkspace, 'active-problem.json')));
  const problem = readSolverProblem(ordinaryWorkspace, ordinary.activeProblemPath);
  const ordinaryFlags = proofArgs.map(arg =>
    arg === proofWorkspace
      ? ordinaryWorkspace
      : arg === proofOutput
        ? ordinaryOutput
        : arg === task
          ? ordinaryTask
          : arg,
  );
  const ordinaryCandidate = path.join(directory, 'ordinary-candidate.lean');
  fs.writeFileSync(
    ordinaryCandidate,
    ordinarySource
      .replace('by sorry', 'by rfl')
      .replace('by sorry', 'by exact Nat.zero_add n')
      .replace('by sorry', 'by rfl'),
  );
  const invokeOrdinary = (...flags: string[]) =>
    exec(
      binary,
      ['run', '--codex', nativeAppServer, '--no-explanations', '--max-turns', '1', ...ordinaryFlags, ...flags],
      {
        cwd: source,
        env: {
          ...nativeEnv,
          FIXTURE_REPLAY_PROOF: ordinaryCandidate,
          FIXTURE_LOG: path.join(directory, 'ordinary.log'),
        },
        timeout: 90_000,
      },
    );
  const oldRequests = requests.length;
  for (const changes of [
    { publicObligations: ordinary.publicObligations.slice(0, 1) },
    { baseCommit: 'f'.repeat(40) },
    { environmentDigest: 'f'.repeat(64) },
    { contract: { ...ordinary.contract, formalStatement: 'theorem other : True := by trivial' } },
  ]) {
    fs.writeFileSync(ordinary.activeProblemPath, JSON.stringify({ ...ordinary, ...changes }));
    await assert.rejects(invokeOrdinary(), /lean_task_identity_changed/u);
  }
  fs.writeFileSync(ordinary.activeProblemPath, JSON.stringify(ordinary));
  const protectedFile = path.join(ordinary.projectRoot, 'Challenge.lean');
  fs.writeFileSync(protectedFile, ordinarySource.replace('marker : Nat := 0', 'marker : Nat := 1'));
  await assert.rejects(invokeOrdinary(), /lean_task_protected_file_changed/u);
  fs.writeFileSync(protectedFile, ordinarySource);
  assert.equal(requests.length, oldRequests);
  assert.equal(fs.existsSync(ordinaryOutput + '.runtime'), false);
  await invokeOrdinary().catch(error => {
    throw new Error(
      JSON.stringify(json(ordinaryOutput)) + fs.readFileSync(path.join(directory, 'ordinary.log'), 'utf8'),
      { cause: error },
    );
  });
  const ordinaryReport = json(ordinaryOutput);
  assert.equal(ordinaryReport.status, 'evaluated_passed');
  const ordinaryState = readSolverRunState(ordinaryReport.stateFile);
  assert.deepEqual(ordinaryState.problem, problem);
  const independent = ordinaryReport.evaluator.verification;
  assert.notEqual(independent.verification.sessionId, ordinaryState.check!.verification!.sessionId);
  assert.equal(independent.commit, ordinaryState.check!.commit);
  assert.deepEqual(
    independent.verification.results.map((r: { theoremName: string }) => r.theoremName),
    ['User.left', 'User.Nested.right', 'User.Nested.hashMapSize'],
  );
  assert.equal(ordinaryReport.solver_ready_receipt_valid, true);
  const savedOrdinary = fs.readFileSync(ordinaryReport.stateFile);
  await invokeOrdinary('--resume');
  await exec(
    process.execPath,
    [hosted, '--codex', nativeAppServer, '--no-explanations', '--max-turns', '1', ...ordinaryFlags, '--resume'],
    { cwd: source, env: nativeEnv },
  );
  assert.deepEqual(fs.readFileSync(ordinaryReport.stateFile), savedOrdinary);
  // The original target uses a definition from a committed pack. Both verifier
  // sessions must reconstruct the target under the same frozen library.
  const packedWorkspace = path.join(directory, 'packed-standard', 'workspace');
  const packedOutput = path.join(directory, 'packed-standard', 'result.json');
  const packedSource = [
    'import Submission.Library.Fixture.Bump',
    'theorem packed (n : Nat) : Fixture.bump n = n + 1 := by sorry',
    '',
  ].join('\n');
  const libFile = 'Submission/Library/Fixture/Bump.lean';
  const libSource = [
    'namespace Fixture',
    'def bump (n : Nat) : Nat := n + 1',
    'theorem bump_spec (n : Nat) : bump n = n + 1 := by rfl',
    'end Fixture',
    '',
  ].join('\n');
  const packedInput = path.join(directory, 'packed.lean');
  const packedTask = path.join(directory, 'packed-task.md');
  const packFile = path.join(directory, 'pack.json');
  fs.writeFileSync(packedInput, packedSource);
  fs.writeFileSync(packedTask, 'Prove the property of the frozen bump definition.\n');
  fs.writeFileSync(
    packFile,
    JSON.stringify({
      schema: 'theorem-os.library-pack.v1',
      modules: [
        {
          file: libFile,
          source: libSource,
          origin: { kind: 'upstream', repository: 'fixture', commit: 'a'.repeat(40), file: 'Fixture/Bump.lean' },
        },
      ],
    }),
  );
  const { stdout: packedReceipt } = await exec(
    binary,
    [
      'bootstrap-lean-task',
      '--source',
      packedInput,
      '--task-file',
      packedTask,
      '--workspace',
      packedWorkspace,
      '--library-pack',
      packFile,
    ],
    { cwd: source, env: nativeEnv },
  );
  const packed = JSON.parse(packedReceipt) as ReturnType<typeof bootstrapLeanTask>;
  const packedCandidate = path.join(directory, 'packed-candidate.lean');
  fs.writeFileSync(packedCandidate, packedSource.replace('by sorry', 'by exact Fixture.bump_spec n'));
  const packedFlags = proofArgs.map(arg =>
    arg === proofWorkspace ? packedWorkspace : arg === proofOutput ? packedOutput : arg === task ? packedTask : arg,
  );
  const preflightOutput = path.join(directory, 'packed-standard', 'preflight.json');
  const packedPreflightFlags = packedFlags.map(arg => (arg === packedOutput ? preflightOutput : arg));
  await exec(binary, ['run', '--startup-only', '--check-statement', ...packedPreflightFlags], {
    cwd: source,
    env: nativeEnv,
  });
  assert.equal(json(preflightOutput).status, 'prepared');
  assert.equal(json(json(preflightOutput).stateFile).turns, 0);
  for (const name of ['statement-diagnostics.json', 'library-pack-diagnostics.json']) {
    const report = json(path.join(preflightOutput + '.runtime', name));
    assert.equal(report.schema, 'theoremos.statement-check.v1');
    assert.equal(report.commit, packed.baseCommit);
    assert.equal(report.exitCode, 0);
  }
  const invalidWorkspace = path.join(directory, 'invalid-statement', 'workspace');
  const invalidOutput = path.join(directory, 'invalid-statement', 'result.json');
  const invalid = bootstrapLeanTask(invalidWorkspace, {
    source: 'theorem bad_statement : MissingType := by sorry\n',
    task: 'Check the original declaration.',
  });
  await assert.rejects(
    exec(
      binary,
      [
        'run',
        '--startup-only',
        '--check-statement',
        ...proofArgs.map(arg =>
          arg === proofWorkspace ? invalidWorkspace : arg === proofOutput ? invalidOutput : arg,
        ),
      ],
      { cwd: source, env: nativeEnv },
    ),
    (error: unknown) => (error as { code: number }).code === 1,
  );
  assert.equal(json(invalidOutput).reason, 'math_statement_check_failed');
  const statementFailure = json(path.join(invalidOutput + '.runtime', 'statement-diagnostics.json'));
  assert.equal(statementFailure.commit, invalid.baseCommit);
  assert.match(JSON.stringify(statementFailure.messages), /MissingType/u);
  const invokePacked = (...flags: string[]) =>
    exec(
      binary,
      [
        'run',
        '--codex',
        nativeAppServer,
        '--no-explanations',
        '--check-statement',
        '--max-turns',
        '1',
        ...packedFlags,
        ...flags,
      ],
      {
        cwd: source,
        env: { ...nativeEnv, FIXTURE_REPLAY_PROOF: packedCandidate },
        timeout: 90_000,
      },
    );
  await invokePacked().catch(error => {
    throw new Error(fs.existsSync(packedOutput) ? fs.readFileSync(packedOutput, 'utf8') : String(error), {
      cause: error,
    });
  });
  const packedReport = json(packedOutput);
  assert.equal(packedReport.status, 'evaluated_passed', JSON.stringify(packedReport));
  assert.equal(json(path.join(packedOutput + '.runtime', 'statement-diagnostics.json')).commit, packed.baseCommit);
  assert.equal(packedReport.evaluator.verification.verification.results[0].theoremName, 'packed');
  const packedArchive = fs.readFileSync(packedReport.stateFile);
  await invokePacked('--resume');
  assert.deepEqual(fs.readFileSync(packedReport.stateFile), packedArchive);
  fs.appendFileSync(path.join(packed.projectRoot, libFile), '-- changed');
  await assert.rejects(invokePacked('--resume'), /math_library_pack_changed/);
  assert.deepEqual(fs.readFileSync(packedReport.stateFile), packedArchive);
  // The external gate runs after kernel acceptance. Reopening a verdict must not rerun the command.
  for (const [name, command, code, reason] of [
    ['pass', 'test -f Submission.lean && printf isolated > Submission.lean && printf passed', 0, undefined],
    ['reject', 'exit 3', 2, undefined],
    [
      'unavailable',
      "head -c 24000 /dev/zero | tr '\\0' x >&2; printf '\\ncp: output: Read-only file system\\n' >&2; exit 1",
      1,
      'math_evaluator_environment_unavailable',
    ],
    ['timeout', 'sleep 90', 1, 'math_evaluation_timeout'],
  ] as const) {
    const ws = path.join(directory, 'external-' + name, 'workspace');
    bootstrapLocalExample(ws);
    const resultFile = path.join(directory, 'external-' + name, 'result.json');
    const flags = proofArgs.map(arg => (arg === proofWorkspace ? ws : arg === proofOutput ? resultFile : arg));
    const invoke = (evaluator: string, ...extra: string[]) =>
      exec(
        binary,
        [
          'run',
          '--codex',
          nativeAppServer,
          '--no-explanations',
          '--max-turns',
          '1',
          ...flags,
          '--evaluator-command',
          evaluator,
          ...(name === 'timeout' ? ['--evaluator-timeout-seconds', '3'] : []),
          ...extra,
        ],
        { cwd: source, env: { ...nativeEnv, FIXTURE_REPLAY_PROOF: replay }, timeout: 90_000 },
      );
    if (code === 0) await invoke(command);
    else await assert.rejects(invoke(command), { code });
    const result = json(resultFile);
    assert.equal(result.status, code === 0 ? 'evaluated_passed' : code === 2 ? 'evaluated_failed' : 'runtime_error');
    assert.equal(result.reason, reason);
    assert.equal(result.solver_ready_receipt_valid, true);
    if (name !== 'timeout') {
      assert.equal(result.evaluator.method, 'external-command');
      assert.equal(result.evaluator.result.sandboxBackend, 'bwrap');
    }
    if (code !== 1) {
      const state = fs.readFileSync(result.stateFile);
      if (code === 0) await invoke(command, '--resume');
      else await assert.rejects(invoke(command, '--resume'), { code });
      await assert.rejects(invoke('exit 42', '--resume'), /math_resume_identity_changed/);
      assert.deepEqual(fs.readFileSync(result.stateFile), state);
      assert.deepEqual(json(resultFile), result);
    }
  }
  const negativeWorkspace = path.join(directory, 'native-negative', 'workspace');
  bootstrapLocalExample(negativeWorkspace);
  const negativeOutput = path.join(directory, 'native-negative', 'result.json');
  const negativeArgs = proofArgs.map(arg =>
    arg === proofWorkspace ? negativeWorkspace : arg === proofOutput ? negativeOutput : arg,
  );
  await assert.rejects(
    exec(binary, ['run', '--codex', nativeAppServer, '--no-explanations', '--max-turns', '1', ...negativeArgs], {
      cwd: source,
      env: nativeEnv,
    }),
    incomplete,
  );
  assert.equal(json(negativeOutput).status, 'incomplete');
  assert.equal(json(negativeOutput).usage.totalTokens, 4);
  assert.equal(json(negativeOutput).solver_ready_receipt_valid, false);
  for (const first of ['reject', 'empty', 'budget', 'resume', 'missing']) {
    const ws = path.join(directory, 'multi-' + first, 'workspace');
    bootstrapLocalExample(ws);
    const result = path.join(directory, 'multi-' + first, 'result.json');
    const journal = path.join(directory, 'multi-' + first, 'requests.txt');
    const flags = proofArgs.map(arg => (arg === proofWorkspace ? ws : arg === proofOutput ? result : arg));
    const envMulti = {
      ...nativeEnv,
      FIXTURE_TURNS: journal,
      FIXTURE_FIRST: first === 'missing' ? 'empty' : first === 'budget' || first === 'resume' ? 'reject' : first,
      FIXTURE_REPLAY_PROOF: replay,
    };
    const invoke = (turns: number, tokens: number, ...rest: string[]) =>
      exec(
        binary,
        [
          'run',
          '--codex',
          nativeAppServer,
          '--no-explanations',
          '--max-turns',
          String(turns),
          '--max-total-tokens',
          String(tokens),
          ...flags,
          ...rest,
        ],
        { cwd: source, env: envMulti, timeout: 90000 },
      );
    if (first === 'budget' || first === 'missing') {
      await assert.rejects(invoke(3, first === 'budget' ? 4 : 50), incomplete);
      assert.equal(json(result).status, 'limit_reached');
      assert.equal(
        json(result).tokenBudget.reason,
        first === 'budget' ? 'math_total_token_limit' : 'math_model_usage_unavailable',
      );
      await assert.rejects(invoke(3, first === 'budget' ? 4 : 50, '--resume'), incomplete);
      assert.equal(fs.readFileSync(journal, 'utf8').trim().split('\n').length, 1);
    } else {
      if (first === 'resume') await assert.rejects(invoke(1, 0), incomplete);
      await invoke(3, 0, ...(first === 'resume' ? ['--resume'] : []));
      const report = json(result);
      assert.equal(report.status, 'evaluated_passed');
      assert.equal(report.turns, 2);
      assert.equal(report.usage.totalTokens, 8);
      assert.equal(report.tokenBudget.reportedTotalTokens, 8);
      assert.equal(report.tokenBudget.usageComplete, first !== 'empty');
      const ids = fs.readFileSync(journal, 'utf8').trim().split('\n');
      assert.equal(ids.length, 2);
      assert.equal(new Set(ids).size, 2);
      assert.equal(readSolverRunState(report.stateFile).usageAccounting?.reportedTurns, first === 'empty' ? 1 : 2);
    }
  }
  const interruptedWorkspace = path.join(directory, 'interrupted', 'workspace');
  bootstrapLocalExample(interruptedWorkspace);
  const interruptedOutput = path.join(directory, 'interrupted', 'result.json');
  const interruptedArgs = args.map(arg =>
    arg === workspace ? interruptedWorkspace : arg === output ? interruptedOutput : arg,
  );
  const ready = path.join(directory, 'interrupted', 'ready');
  const interruptedJournal = path.join(directory, 'interrupted', 'requests.txt');
  const started = new AbortController();
  const change = fs.promises.watch(path.dirname(ready), { signal: started.signal });
  const marker = (async () => {
    for await (const event of change) if (event.filename === 'ready') return;
  })();
  const child = spawn(
    binary,
    [
      'run',
      '--codex',
      nativeAppServer,
      '--no-explanations',
      '--max-turns',
      '1',
      '--max-run-seconds',
      '30',
      ...interruptedArgs,
    ],
    {
      cwd: source,
      env: { ...nativeEnv, FIXTURE_TURN_READY: ready, FIXTURE_TURNS: interruptedJournal },
      stdio: 'ignore',
    },
  );
  const closed = once(child, 'exit');
  try {
    await Promise.race([
      marker,
      closed.then(([code]) => {
        throw new Error('solver exited before first test turn: ' + code);
      }),
    ]);
    const ackDeadline = Date.now() + 10_000;
    while (!json(interruptedOutput + '.runtime/state.json').usageAccounting?.pending) {
      if (Date.now() > ackDeadline) throw new Error('solver did not archive the active turn');
      await new Promise(r => setTimeout(r, 25));
    }
    await assert.rejects(runOnce(['--resume', ...interruptedArgs]), /math_runtime_lease_busy/);
    child.kill('SIGKILL');
    await closed;
    const limit = Date.now() + 15_000;
    // The surviving effect host holds the same lock until the writer has stopped.
    for (;;) {
      try {
        await exec('/usr/bin/flock', ['--nonblock', interruptedOutput + '.runtime/run.lock', '/bin/true']);
        break;
      } catch (e) {
        if (Date.now() > limit) throw e;
        await new Promise(r => setTimeout(r, 25));
      }
    }
    const cancelled = json(interruptedOutput);
    assert.equal(cancelled.status, 'limit_reached');
    assert.equal(cancelled.reason, 'math_run_stopped');
    assert.throws(() => process.kill(Number(fs.readFileSync(ready, 'utf8')), 0), { code: 'ESRCH' });
    await assert.rejects(
      exec(
        process.execPath,
        [hosted, '--codex', nativeAppServer, '--no-explanations', '--max-turns', '1', '--resume', ...interruptedArgs],
        { cwd: source, env: nativeEnv },
      ),
      incomplete,
    );
    assert.equal(readSolverRunState(cancelled.stateFile).turns, 1);
    await exec(
      binary,
      ['run', '--codex', nativeAppServer, '--no-explanations', '--max-turns', '2', '--resume', ...interruptedArgs],
      {
        cwd: source,
        env: { ...nativeEnv, FIXTURE_TURNS: interruptedJournal, FIXTURE_REPLAY_PROOF: replay },
        timeout: 90000,
      },
    );
    const recovered = json(interruptedOutput);
    assert.equal(recovered.status, 'evaluated_passed');
    assert.equal(recovered.turns, 2);
    assert.equal(recovered.tokenBudget.usageComplete, false);
    assert.equal(recovered.usage.totalTokens, 8);
    const dispatched = fs.readFileSync(interruptedJournal, 'utf8').trim().split('\n');
    assert.equal(dispatched.length, 2);
    assert.equal(new Set(dispatched).size, 2);
  } finally {
    started.abort();
    if (child.exitCode === null && child.signalCode === null) child.kill('SIGTERM');
  }
  // Simulate the installed package entry, invoked from an unrelated working directory.
  const installed = path.join(source, 'target/release/theorem-os');
  fs.mkdirSync(path.dirname(installed), { recursive: true });
  fs.symlinkSync(binary, installed);
  const packageEntry = path.join(source, 'bin/theorem-os');
  const packagedWorkspace = path.join(directory, 'packaged-preflight', 'workspace');
  bootstrapLocalExample(packagedWorkspace);
  const packagedOutput = path.join(directory, 'packaged-preflight', 'result.json');
  const preflightFlags = [
    '--startup-only',
    '--workers',
    '1',
    '--workspace',
    packagedWorkspace,
    '--output',
    packagedOutput,
    '--task-file',
    task,
    '--build-manifest',
    manifest,
  ];
  await exec(packageEntry, ['run', ...preflightFlags], { cwd: directory, env: nativeEnv });
  const packagedState = path.join(packagedOutput + '.runtime', 'state.json');
  const prepared = fs.readFileSync(packagedState);
  assert.equal(JSON.parse(prepared.toString()).turns, 0);
  await exec(packageEntry, ['run', '--resume', ...preflightFlags], { cwd: directory, env: nativeEnv });
  assert.deepEqual(fs.readFileSync(packagedState), prepared);
  const seedSource = path.join(directory, 'seed-history.json');
  const seedOutput = path.join(directory, 'seed-destination.json');
  const seedFlags = [...preflightFlags, '--research-mode', 'skill', '--skill-loading', 'file'];
  for (const output of [seedSource, seedOutput]) {
    const args = seedFlags.map(value => (value === packagedOutput ? output : value));
    await exec(process.execPath, [hosted, ...args], { cwd: source, env });
  }
  const seedState = seedSource + '.runtime/state.json';
  const seedStateBefore = fs.readFileSync(seedState);
  const seedTree = path.join(path.dirname(seedState), 'worktree');
  fs.writeFileSync(path.join(seedTree, 'RESEARCH.md'), 'Offline continuation fixture.\n');
  await exec('git', ['add', '--', 'RESEARCH.md'], { cwd: seedTree, env });
  await exec(
    'git',
    ['-c', 'user.name=TheoremOS', '-c', 'user.email=fixture@localhost', 'commit', '--no-gpg-sign', '-qm', 'Fixture'],
    { cwd: seedTree, env },
  );
  const seedArgs = ['continuation-seed', '--source-run', seedSource, '--run', seedOutput, '--build-manifest', manifest];
  const seed = async () => {
    const result = await exec(packageEntry, seedArgs, { cwd: directory, env: nativeEnv });
    const [installed, completed] = result.stdout
      .trim()
      .split('\n')
      .map(line => JSON.parse(line));
    assert.equal(installed.event, 'continuation_seed_installed');
    assert.equal(completed.stage, 'complete');
    assert.deepEqual(completed.checked, []);
    return completed;
  };
  const seeded = await seed();
  assert.deepEqual(await seed(), seeded);
  assert.deepEqual(fs.readFileSync(seedState), seedStateBefore);
  assert.equal(
    fs.readFileSync(path.join(seedOutput + '.runtime', 'worktree/RESEARCH.md'), 'utf8'),
    'Offline continuation fixture.\n',
  );
  // The package entry gives the native owner the frozen solver bundle, while the peer drives
  // the Codex team protocol over stdio. Lead and member exchange mail, replay one operation and stop with both targets open.
  const teamWorkspace = path.join(directory, 'team', 'workspace');
  bootstrapLocalExample(teamWorkspace);
  const teamOutput = path.join(directory, 'team', 'result.json');
  const teamPeer = path.join(directory, 'team-peer');
  const teamLog = path.join(teamOutput + '.runtime', 'worktree', '.scratch', 'peer.jsonl');
  fs.copyFileSync(path.join(root, 'tests/fixtures/native-team-peer.py'), teamPeer);
  fs.chmodSync(teamPeer, 0o700);
  const teamFlags = [
    '--agent-team',
    '2',
    '--skill-loading',
    'file',
    '--codex',
    teamPeer,
    '--no-explanations',
    '--max-turns',
    '2',
    '--max-run-seconds',
    '40',
    '--max-turn-seconds',
    '20',
    '--workspace',
    teamWorkspace,
    '--output',
    teamOutput,
    '--task-file',
    task,
    '--build-manifest',
    manifest,
  ];
  const ownerBin = path.join(directory, 'owner-bin');
  const ownerLog = path.join(ownerBin, 'launched.jsonl');
  fs.mkdirSync(ownerBin);
  // Preserve the PID and signal contract of the configured Bun executable.
  fs.writeFileSync(
    path.join(ownerBin, 'bun'),
    '#!/bin/sh\nfor arg do case "$arg" in --theoremos-research-owner=*) echo owner >> "$FIXTURE_OWNER_LOG";; esac; done\nexec "$FIXTURE_BUN" "$@"\n',
    { mode: 0o700 },
  );
  const teamTestEnv = {
    ...env,
    PATH: ownerBin + ':/usr/bin:/bin',
    FIXTURE_BUN: process.execPath,
    FIXTURE_OWNER_LOG: ownerLog,
  };
  await assert.rejects(
    exec(packageEntry, ['run', ...teamFlags], { cwd: directory, env: teamTestEnv, timeout: 65000 }),
    incomplete,
  );
  const teamResult = json(teamOutput);
  const teamState = readSolverRunState(teamResult.stateFile);
  assert.equal(teamState.researchDelegation?.maxAgents, 2);
  assert.equal(teamState.agentTeam?.transport, 'native-agent-control');
  assert.equal(teamState.agentTeam?.nativeControl?.rootThreadId, 'offline-team-root', JSON.stringify(teamResult));
  assert.equal(teamState.turns, 2);
  assert.equal(fs.readFileSync(ownerLog, 'utf8'), 'owner\n');
  assert(fs.readFileSync(teamLog, 'utf8').includes('peer-turnFinished'));
  assert.equal(teamResult.status, 'incomplete');
  await assert.rejects(
    exec(packageEntry, ['run', '--resume', ...teamFlags], { cwd: directory, env: teamTestEnv, timeout: 65000 }),
    incomplete,
  );
  assert.equal(readSolverRunState(teamResult.stateFile).turns, 2);
  assert.equal(fs.readFileSync(ownerLog, 'utf8'), 'owner\nowner\n');
  const member = teamState.agentTeam!.workers[0]!;
  assert.equal(member.turns, 1);
  assert.equal(member.native?.agentPath, '/root/analyst');
  const traffic = teamState.agentTeam!.nativeControl!.mailbox.filter(m => m.sentAt !== undefined);
  assert.deepEqual(
    traffic.map(m => [m.author, m.recipient, m.message?.text]),
    [
      ['/root', '/root/analyst', 'Did you receive the assignment?'],
      ['/root/analyst', '/root', 'I received the assignment.'],
    ],
  );
  const acceptedTeamWorkspace = path.join(directory, 'team-accepted', 'workspace');
  const acceptedTeamOutput = path.join(directory, 'team-accepted', 'result.json');
  bootstrapLocalExample(acceptedTeamWorkspace);
  const acceptedTeamFlags = teamFlags.map(arg =>
    arg === teamWorkspace ? acceptedTeamWorkspace : arg === teamOutput ? acceptedTeamOutput : arg,
  );
  await exec(packageEntry, ['run', ...acceptedTeamFlags], {
    cwd: directory,
    env: { ...teamTestEnv, FIXTURE_TEAM_PROOF: replay },
    timeout: 90_000,
  });
  const acceptedTeam = json(acceptedTeamOutput);
  const acceptedTeamState = readSolverRunState(acceptedTeam.stateFile);
  const teamVerification = acceptedTeam.evaluator.verification;
  assert.equal(acceptedTeam.status, 'evaluated_passed');
  assert.equal(acceptedTeam.completion_signal_valid, true);
  assert.equal(acceptedTeam.evaluator.method, 'host-lean-kernel-all-targets');
  assert.equal(teamVerification.verification.results.length, 2);
  assert.equal(teamVerification.commit, acceptedTeamState.check?.commit);
  assert.notEqual(teamVerification.verification.sessionId, acceptedTeamState.check?.verification?.sessionId);
  const runExample = (action: string, target: string, ...args: string[]) =>
    exec(packageEntry, ['example', action, '--dir', target, ...args], {
      cwd: directory,
      env: { ...nativeEnv, FIXTURE_REPLAY_PROOF: replay },
      timeout: 90_000,
    });
  const preparedCase = path.join(directory, 'prepared-example');
  await runExample('prepare', preparedCase, '--codex', nativeAppServer, '--no-explanations', '--max-turns', '1');
  assert.equal(json(path.join(preparedCase, 'case.json')).workers, 1);
  await runExample('check', preparedCase);
  assert.equal(json(path.join(preparedCase, 'summary.json')).status, 'prepared');
  await runExample('resume', preparedCase);
  assert.equal(json(path.join(preparedCase, 'summary.json')).modelInvoked, true);
  await runExample('resume', preparedCase);
  assert.equal(json(path.join(preparedCase, 'summary.json')).modelInvoked, false);
  const solveCase = path.join(directory, 'solve-example');
  await runExample('prepare', solveCase, '--codex', nativeAppServer, '--no-explanations', '--max-turns', '1');
  await runExample('solve', solveCase);
  assert.equal(json(path.join(solveCase, 'summary.json')).status, 'evaluated_passed');
  const replayCase = path.join(directory, 'offline-replay');
  const historical = path.join(directory, 'historical-example');
  fs.mkdirSync(historical);
  fs.writeFileSync(
    path.join(historical, 'case.json'),
    JSON.stringify({
      schema: 'theorem-os.example-case.v1',
      mode: 'model',
      workers: 2,
      component: 'historical',
      model: 'a',
      effort: 'high',
    }),
  );
  const legacyBin = path.join(directory, 'historical-bin');
  fs.mkdirSync(legacyBin);
  fs.writeFileSync(path.join(legacyBin, 'bun'), '#!/bin/sh\nprintf "%s\\n" "$@"\n', { mode: 0o700 });
  const handed = await exec(packageEntry, ['example', 'resume', '--dir', historical], {
    cwd: directory,
    env: { ...nativeEnv, PATH: legacyBin + ':/usr/bin:/bin' },
  });
  assert.deepEqual(handed.stdout.trim().split('\n'), [
    path.join(source, 'bin/math.ts'),
    'example',
    'resume',
    '--dir',
    historical,
  ]);
  // Incomplete invocations preserve the old package's defaults, usage and frozen-bundle checks.
  for (const missing of ['--task-file', '--build-manifest']) {
    const flags = [
      '--workers',
      '1',
      '--workspace',
      teamWorkspace,
      '--output',
      path.join(directory, 'missing-result'),
      '--task-file',
      task,
      '--build-manifest',
      manifest,
    ];
    flags.splice(flags.indexOf(missing), 2);
    const reply = await exec(packageEntry, ['run', ...flags], {
      cwd: directory,
      env: { ...nativeEnv, PATH: legacyBin + ':/usr/bin:/bin' },
    });
    assert.deepEqual(reply.stdout.trim().split('\n'), [path.join(source, 'bin/math.ts'), 'run', ...flags]);
    assert(!fs.existsSync(path.join(directory, 'missing-result.runtime')));
  }
  const oldTeam = path.join(directory, 'old-team');
  fs.mkdirSync(oldTeam + '.runtime');
  const retiredTeam = structuredClone(teamState);
  delete retiredTeam.agentTeam!.transport;
  fs.writeFileSync(path.join(oldTeam + '.runtime', 'state.json'), JSON.stringify(retiredTeam));
  const retiredArgs = ['--resume', ...teamFlags.map(v => (v === teamOutput ? oldTeam : v))];
  const retiredReply = await exec(packageEntry, ['run', ...retiredArgs], {
    cwd: directory,
    env: { ...env, PATH: legacyBin + ':/usr/bin:/bin' },
  });
  assert.deepEqual(retiredReply.stdout.trim().split('\n'), [path.join(source, 'bin/math.ts'), 'run', ...retiredArgs]);
  // Newly prepared native cases and preset replay work in a checkout with neither
  // the JavaScript dependencies nor previously built Bun artifacts.
  fs.rmSync(path.join(source, 'node_modules'));
  fs.renameSync(path.join(source, 'out'), path.join(directory, 'retired-out'));
  const nativeCase = path.join(directory, 'rust-only-example');
  await runExample('prepare', nativeCase, '--native-only', '--codex', nativeAppServer, '--max-turns', '1');
  const nativeManifest = json(path.join(nativeCase, 'case.json')).buildManifestRef;
  assert.equal(json(nativeManifest).schema, 'theorem-os.native-build-manifest.v1');
  const preflightProfile = path.join(directory, 'sub2api-preflight');
  fs.mkdirSync(preflightProfile);
  const authInvoked = path.join(directory, 'preflight-auth-invoked');
  const auth = path.join(preflightProfile, 'auth');
  fs.writeFileSync(auth, '#!/bin/sh\ntouch "$1"\nexit 1\n', { mode: 0o700 });
  fs.writeFileSync(
    path.join(preflightProfile, 'config.toml'),
    `model_provider = "sub2api"
[model_providers.sub2api]
base_url = "http://127.0.0.1:${address.port}/v1"
[model_providers.sub2api.auth]
command = ${JSON.stringify(auth)}
args = [${JSON.stringify(authInvoked)}]
`,
  );
  await exec(packageEntry, ['example', 'check', '--dir', nativeCase], {
    cwd: directory,
    env: { ...nativeEnv, CODEX_HOME: preflightProfile },
    timeout: 90_000,
  });
  assert.equal(json(path.join(nativeCase, 'summary.json')).status, 'prepared');
  assert(!fs.existsSync(authInvoked));
  const nativeResult = path.join(nativeCase, 'result.json');
  const nativeCaseArgs = [
    'run',
    '--resume',
    '--workers',
    '1',
    '--workspace',
    path.join(nativeCase, 'workspace'),
    '--output',
    nativeResult,
    '--task-file',
    path.join(nativeCase, 'task.md'),
    '--build-manifest',
    nativeManifest,
    '--codex',
    nativeAppServer,
    '--max-turns',
    '1',
  ];
  await exec(packageEntry, nativeCaseArgs, {
    cwd: directory,
    env: { ...nativeEnv, FIXTURE_REPLAY_PROOF: replay },
    timeout: 90_000,
  });
  assert.equal(json(nativeResult).status, 'evaluated_passed');
  await runExample('resume', nativeCase);
  assert.equal(json(path.join(nativeCase, 'summary.json')).modelInvoked, false);
  const edited = json(nativeManifest);
  edited.runtime.sha256 = '0'.repeat(64);
  fs.chmodSync(nativeManifest, 0o600);
  fs.writeFileSync(nativeManifest, JSON.stringify(edited));
  fs.chmodSync(nativeManifest, 0o400);
  await assert.rejects(runExample('resume', nativeCase), /math_build_artifact_changed/);
  const beforeReplay = requests.length;
  const played = await runExample('replay', replayCase);
  assert.equal(requests.length, beforeReplay);
  const checks = played.stdout
    .split('\n')
    .filter(line => line.startsWith('{'))
    .map(line => JSON.parse(line))
    .filter(event => event.event === 'proof_checked');
  assert.deepEqual(
    checks.map(record => record.passed),
    [false, true],
  );
  const replayed = json(path.join(replayCase, 'result.json'));
  assert.equal(replayed.status, 'evaluated_passed');
  assert.equal(replayed.turns, 2);
  assert.equal(replayed.example.source, 'preset-replay');
  assert.equal(replayed.example.modelInvoked, false);
  assert.equal(readSolverRunState(replayed.stateFile).moduleConfiguration?.versions.M1, 'preset-addition-replay-v1');
  assert.equal(replayed.evaluator.verification.verification.results.length, 2);
  const replayManifest = json(path.join(replayCase, 'case.json')).buildManifestRef;
  const formalized = await exec(
    packageEntry,
    [
      'formalize',
      '--phase',
      'replay',
      '--directory',
      path.join(directory, 'rust-only-formalization'),
      '--build-manifest',
      replayManifest,
    ],
    { cwd: directory, env: nativeEnv, timeout: 90_000 },
  );
  assert.equal(JSON.parse(formalized.stdout).status, 'approved');
  assert.equal(JSON.parse(formalized.stdout).modelInvoked, false);
  assert(!fs.existsSync(path.join(source, 'out')));
  await assert.rejects(runExample('replay', replayCase), /Example directory already exists/);
  assert(requests.length >= 17);
  assert(requests.every(r => r === 'HEAD /v1/models'));
  console.log(
    'Rust CLI verified independent and team runs, two-way team message replay, interrupted dispatch, prepared Lean-task identity and independent kernel acceptance.',
  );
} finally {
  server.close();
  fs.rmSync(directory, { recursive: true, force: true });
}
