// Run under Bubblewrap so the fixed gateway address can only reach this fixture.
import assert from 'node:assert/strict';
import { execFile, spawn } from 'node:child_process';
import { once } from 'node:events';
import fs from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { promisify } from 'node:util';
import { readSolverRunState } from '../src/solver/archive';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const cli = path.resolve(process.env.THEOREMOS_TEST_CLI ?? path.join(root, 'target/release/theorem-os'));
const parent = process.env.TMPDIR ?? process.env.RUNNER_TEMP ?? '/data/lzh/default-storage/tmp';
const fixture = String.raw`#!/usr/bin/python3
import json, os, sys, tomllib, urllib.request, urllib.error
cap = os.environ['THEOREM_OS_MODEL_RELAY_CAPABILITY']
assert cap != 'fixture-host-credential'
assert 'SUB2API_WESTLAKE_API_KEY' not in os.environ
with open(os.path.join(os.environ['CODEX_HOME'], 'config.toml'), 'rb') as f:
    profile = tomllib.load(f)['model_providers']['sub2api']
assert 'auth' not in profile and profile['env_key'] == 'THEOREM_OS_MODEL_RELAY_CAPABILITY'
assert profile['base_url'] != 'http://127.0.0.1:8080/v1'
def emit(frame):
    print(json.dumps(frame), flush=True)
def request(prompt, code=200, auth=cap, route='/responses'):
    payload = dict(model='deepseek-flash', reasoning={'effort':'high'}, input=prompt,
                   store=False, stream=True, client_metadata={'thread_id':'fixture-thread'})
    req = urllib.request.Request(profile['base_url']+route, data=json.dumps(payload).encode(),
                                 headers={'Authorization':'Bearer '+auth,'Content-Type':'application/json'})
    client = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    try:
        with client.open(req, timeout=20) as res:
            assert res.status == code
            result = res.read().decode()
            assert 'fixture-host-credential' not in result
            return result
    except urllib.error.HTTPError as e:
        assert e.code == code, (e.code, e.read())
        return json.loads(e.read())['error']['code']
thread = 'fixture-thread'
mode = os.environ['FIXTURE_MODE']
for line in sys.stdin:
    msg = json.loads(line)
    params = msg.get('params', {})
    method = msg.get('method')
    def reply(result):
        emit(dict(id=msg['id'], result=result))
    if method == 'initialize':
        reply({})
    elif method in ('thread/start', 'thread/resume'):
        if mode == 'resume':
            assert method == 'thread/resume' and params['threadId'] == thread
        config = params['config']
        assert config['model_providers.sub2api.base_url'] == profile['base_url']
        assert 'THEOREM_OS_MODEL_RELAY_CAPABILITY' in config['shell_environment_policy.exclude']
        reply(dict(thread={'id':thread}, model='deepseek-flash', modelProvider='sub2api',
            reasoningEffort='high', approvalPolicy='never',
            activePermissionProfile={'id':config['default_permissions']}))
    elif method in ('fs/watch','fs/unwatch'):
        reply({'path':params.get('path','/')})
    elif method == 'turn/start':
        turn = params['clientUserMessageId']
        reply({'turn':{'id':turn,'status':'inProgress'}})
        if mode == 'complete':
            assert request('unauthenticated', 401, 'wrong') == 'invalid_relay_authorization'
            assert request('wrong route', 404, route='/responses?forward=1') == 'unknown_relay_route'
            assert '[redacted]' in request(mode)
            assert request('over budget', 403) == 'math_total_token_limit'
        else:
            request(mode)
        emit(dict(method='thread/tokenUsage/updated', params=dict(threadId=thread, turnId=turn,
             tokenUsage={'total':{'inputTokens':1000, 'outputTokens':1000, 'totalTokens':2000}})))
        emit(dict(method='item/completed', params=dict(threadId=thread, turnId=turn,
             item={'type':'agentMessage','text':'Fixture completed.'})))
        emit(dict(method='turn/completed', params=dict(threadId=thread,
             turn={'id':turn,'status':'completed','items':[]})))
`;

const inheritedNetwork = process.env.THEOREMOS_TEST_PARENT_NET_NS;
if (!inheritedNetwork || fs.readlinkSync('/proc/self/ns/net') === inheritedNetwork)
  throw new Error('Run this fixture in its own Bubblewrap networking namespace.');

const dir = fs.realpathSync(fs.mkdtempSync(path.join(parent, 'native-sub2api-')));
const read = (p: string) => JSON.parse(fs.readFileSync(p, 'utf8'));
const env = {
  PATH: '/usr/bin:/bin',
  HOME: path.join(dir, 'home'),
  ELAN_HOME: process.env.ELAN_HOME ?? path.join(os.homedir(), '.elan'),
  CODEX_HOME: path.join(dir, 'profile'),
  TMPDIR: dir,
  DEEPSCIENTIST_MATH_ENV_FILE: path.join(dir, 'no.env'),
  SUB2API_WESTLAKE_API_KEY: 'fixture-host-credential',
};
const exec = promisify(execFile);
const app = path.join(dir, 'app');
const auth = path.join(env.CODEX_HOME, 'auth');
const secret = 'fixture-host-credential';
const conf = path.join(env.CODEX_HOME, 'config.toml');
const caseDir = (mode: string) => path.join(dir, mode);
const ledgerPath = (mode: string) => path.join(caseDir(mode), 'result.json.runtime/state.json');
const turnRequests: string[] = [];
let seenPending: (() => void) | undefined;
let seenError: unknown;
let pendingSnapshot: string | undefined;
const server = http.createServer(async (req, res) => {
  try {
    if (req.method === 'HEAD' && req.url === '/v1/models') return void res.writeHead(401).end();
    assert.equal(req.url, '/v1/responses');
    assert.equal(req.headers.authorization, 'Bearer ' + secret);
    assert.equal(req.headers.host, '127.0.0.1:8080');
    const chunks: Buffer[] = [];
    for await (const chunk of req) chunks.push(chunk);
    const { input } = JSON.parse(Buffer.concat(chunks).toString('utf8'));
    turnRequests.push(input);
    const snapshot = fs.readFileSync(ledgerPath(input === 'resume' ? 'cancel' : input), 'utf8');
    const state = JSON.parse(snapshot);
    const receipt = state.requestUsageAccounting.receipts.at(-1);
    assert.equal(receipt.status, 'pending');
    assert.equal(receipt.threadId, 'fixture-thread');
    res.writeHead(200, { 'Content-Type': 'text/event-stream' });
    if (input === 'cancel') {
      pendingSnapshot = snapshot;
      res.flushHeaders();
      seenPending?.();
      return;
    }
    res.write('data: {"type":"response.output_text.delta","delta":"' + secret.slice(0, 12));
    setTimeout(() => {
      res.write(secret.slice(12) + '"}\n\n');
      res.write(
        'data: ' +
          JSON.stringify({
            type: 'response.completed',
            response: { id: 'resp-' + input, usage: { input_tokens: 5, output_tokens: 3, total_tokens: 8 } },
          }) +
          '\n\n',
      );
      // A terminal event releases the client even while the upstream body is open.
    }, 30);
  } catch (error) {
    seenError = error;
    res.destroy();
  }
});

try {
  fs.mkdirSync(env.HOME);
  fs.mkdirSync(env.CODEX_HOME);
  fs.writeFileSync(app, fixture, { mode: 0o700 });
  fs.writeFileSync(auth, '#!/bin/sh\nprintf "%s" "$SUB2API_WESTLAKE_API_KEY"\n', { mode: 0o700 });
  const profile = `model_provider = "sub2api"
model = "deepseek-flash"
model_reasoning_effort = "high"
sandbox_mode = "workspace-write"
approval_policy = "never"
web_search = "disabled"
[features]
multi_agent = false
[shell_environment_policy]
inherit = "all"
exclude = ["SUB2API_WESTLAKE_API_KEY*"]
[model_providers.sub2api]
name = "Fixture"
wire_api = "responses"
base_url = "http://127.0.0.1:8080/v1"
[model_providers.sub2api.auth]
command = ${JSON.stringify(auth)}
args = []
`;
  fs.writeFileSync(conf, profile);
  server.listen(8080, '127.0.0.1');
  await once(server, 'listening');
  const invoke = (args: string[], mode = 'complete') =>
    exec(cli, args, { cwd: root, env: { ...env, FIXTURE_MODE: mode }, timeout: 90_000 });
  const prepare = (mode: string) =>
    invoke([
      'example',
      'prepare',
      '--dir',
      caseDir(mode),
      '--native-only',
      '--codex',
      app,
      '--max-turns',
      '1',
      '--max-total-tokens',
      '8',
    ]);
  const output = (mode: string) => read(path.join(caseDir(mode), 'result.json'));
  await prepare('complete');
  await assert.rejects(invoke(['example', 'solve', '--dir', caseDir('complete')]), { code: 4 });
  if (seenError) throw seenError;
  assert.deepEqual(turnRequests, ['complete']);
  const completed = output('complete');
  assert.equal(completed.reason, 'math_total_token_limit');
  assert.equal(completed.tokenBudget.enforcement, 'provider-observed-upstream-request-limit');
  assert.equal(completed.tokenBudget.usageComplete, true);
  assert.equal(completed.usage.totalTokens, 8);
  const saved = readSolverRunState(completed.stateFile).requestUsageAccounting!;
  assert.equal(saved.startedRequests, 1);
  assert.equal(saved.reportedRequests, 1);
  assert.equal(saved.receipts?.[0].providerRequestId, 'resp-complete');
  assert.equal(fs.readFileSync(conf, 'utf8'), profile);
  assert.equal(fs.existsSync(path.join(env.CODEX_HOME, 'runtime')), false);

  await prepare('cancel');
  const pending = new Promise<void>(resolve => {
    seenPending = resolve;
  });
  const child = spawn(cli, ['example', 'solve', '--dir', caseDir('cancel')], {
    cwd: root,
    env: { ...env, FIXTURE_MODE: 'cancel' },
    stdio: ['ignore', 'ignore', 'inherit'],
  });
  const exit = once(child, 'exit');
  const cancellationTimeout = setTimeout(() => child.kill('SIGTERM'), 30_000);
  await Promise.race([
    pending,
    exit.then(() => {
      throw seenError ?? new Error('Fixture exited before admission');
    }),
  ]);
  child.kill('SIGTERM');
  assert.deepEqual(await exit, [4, null]);
  clearTimeout(cancellationTimeout);
  const cancelled = output('cancel');
  const settled = readSolverRunState(cancelled.stateFile).requestUsageAccounting!;
  assert.equal(settled.pendingRequests, 0);
  assert.equal(settled.receipts?.[0].missingReason, 'request-cancelled');
  assert.equal(cancelled.tokenBudget.usageComplete, false);
  await assert.rejects(invoke(['example', 'resume', '--dir', caseDir('cancel')], 'resume'), { code: 4 });
  assert.equal(output('cancel').reason, 'math_model_usage_unavailable');
  assert.deepEqual(turnRequests, ['complete', 'cancel']);
  // Restore the checkpoint that would survive if the owner stopped before settlement.
  assert(pendingSnapshot);
  fs.writeFileSync(cancelled.stateFile, pendingSnapshot);
  const cancelledCase = caseDir('cancel');
  await assert.rejects(
    invoke(
      [
        'run',
        '--resume',
        '--workers',
        '1',
        '--no-explanations',
        '--codex',
        app,
        '--workspace',
        path.join(cancelledCase, 'workspace'),
        '--task-file',
        path.join(cancelledCase, 'task.md'),
        '--build-manifest',
        read(path.join(cancelledCase, 'case.json')).buildManifestRef,
        '--output',
        path.join(cancelledCase, 'result.json'),
        '--max-turns',
        '2',
        '--max-total-tokens',
        '0',
      ],
      'resume',
    ),
    { code: 4 },
  );
  if (seenError) throw seenError;
  assert.deepEqual(turnRequests, ['complete', 'cancel', 'resume']);
  const resumed = readSolverRunState(cancelled.stateFile).requestUsageAccounting!;
  assert.equal(resumed.pendingRequests, 0);
  assert.equal(resumed.receipts?.[0].missingReason, 'resumed-without-receipt');
  assert.equal(resumed.receipts?.[1].providerRequestId, 'resp-resume');
  assert.equal(output('cancel').tokenBudget.usageComplete, false);
  console.log(
    'Standalone Sub2API verified pending receipts, request limits, credential isolation, streaming, cancellation and resume.',
  );
} finally {
  server.closeAllConnections();
  server.close();
  fs.rmSync(dir, { recursive: true, force: true });
}
