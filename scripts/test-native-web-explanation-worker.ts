import assert from 'node:assert/strict';
import { execFileSync, spawn } from 'node:child_process';
import { randomUUID } from 'node:crypto';
import { once } from 'node:events';
import fs from 'node:fs';
import { createServer } from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { verifyExplanationEvidence } from '../apps/web/explanation';
import { parseExplanationMessage } from '../apps/web/runner';
import type { WorkerExplanationInput } from '../apps/web/shared';
import { nativeRoleFixture } from '../tests/helpers/nativeRoleFixture';

const localTemp = '/data/lzh/default-storage/tmp';
const tmp = process.env.TMPDIR || (fs.existsSync(localTemp) ? localTemp : os.tmpdir());
const root = fs.realpathSync(fs.mkdtempSync(path.join(tmp, 'theoremos-web-explanation-worker-')));
const secret = 'disposable-web-explanation-key';
const target = 'webExplanationFixture';
const proof = `theorem ${target} (n : Nat) : n + 0 = n := by\n  rfl\n`;
const requests: string[] = [];
let failAudits = false;
let gatewayError: unknown;
const gateway = createServer(async (request, response) => {
  try {
    assert.equal(request.method, 'POST');
    assert.equal(request.url, '/v1/responses');
    assert.equal(request.headers.authorization, `Bearer ${secret}`);
    const chunks: Buffer[] = [];
    for await (const chunk of request) chunks.push(chunk);
    const payload = JSON.parse(Buffer.concat(chunks).toString());
    assert.equal(payload.model, 'deepseek-flash');
    assert.equal(payload.store, false);
    assert.deepEqual(payload.reasoning, { effort: 'high' });
    assert(['write', 'audit'].includes(payload.input));
    requests.push(payload.input);
    if (failAudits && payload.input === 'audit') {
      response.writeHead(503, { 'Content-Type': 'application/json' });
      response.end(JSON.stringify({ error: { message: 'Fixture overload' } }));
      return;
    }
    response.writeHead(200, { 'Content-Type': 'application/json' });
    response.end(
      JSON.stringify({
        id: `resp-${requests.length}`,
        status: 'completed',
        usage: { input_tokens: 3, output_tokens: 1, total_tokens: 4 },
      }),
    );
  } catch (error) {
    gatewayError = error;
    response.writeHead(500).end();
  }
});

try {
  const binary = path.join(root, 'bin/theorem-os');
  const tools = path.join(root, 'tools');
  const scratch = path.join(root, 'scratch');
  fs.mkdirSync(path.dirname(binary));
  fs.mkdirSync(tools);
  fs.mkdirSync(scratch);
  fs.copyFileSync(process.env.THEOREMOS_TEST_CLI ?? path.resolve('target/release/theorem-os'), binary);
  for (const tool of ['bwrap', 'git', 'sh']) fs.symlinkSync(`/usr/bin/${tool}`, path.join(tools, tool));

  const lean = path.join(os.homedir(), '.elan/toolchains/leanprover--lean4---v4.36.0');
  const buildIndex = path.join(root, 'build.json');
  const envFile = path.join(root, 'empty.env');
  fs.writeFileSync(envFile, '');
  const env = {
    PATH: `${path.join(lean, 'bin')}:${tools}`,
    TMPDIR: root,
    DEEPSCIENTIST_MATH_ENV_FILE: envFile,
    DEEPSCIENTIST_MATH_TRUSTED_ELAN_ROOTS: lean,
    THEOREMOS_EXPLAIN_ROOT: scratch,
    THEOREMOS_WORKER_BUILD: buildIndex,
  };
  execFileSync('/bin/sh', ['-c', '! command -v bun && ! command -v node'], { env });
  fs.writeFileSync(
    buildIndex,
    execFileSync(binary, ['build', '--native-only', '--state-root', path.join(root, 'build')], { cwd: root, env }),
  );

  const { executable } = nativeRoleFixture(
    path.join(root, 'peer'),
    `
import builtins, traceback

outage = False

def print(line, *, flush):
    if outage:
        message = json.loads(line)
        if message.get('method') == 'turn/completed':
            message['params']['turn'].update(status='failed', items=[],
                error={'codexErrorInfo': {'serverOverloaded': {'httpStatusCode': 503}}})
            line = json.dumps(message)
    builtins.print(line, flush=flush)

def record_fixture_error(kind, error, trace):
    detail = ''.join(traceback.format_exception(kind, error, trace))
    if isinstance(error, urllib.error.HTTPError):
        detail += error.read().decode()
    pathlib.Path('fixture-error').write_text(detail)

sys.excepthook = record_fixture_error

def answer(data, params):
    global outage
    assert params['outputSchema']
    writing = data['schema'].endswith('-write-input.v1')
    format = dict(type='json_schema', name='codex_output_schema', strict=True, schema=params['outputSchema'])
    request = urllib.request.Request('http://127.0.0.1:18888/v1/responses',
        data=json.dumps(dict(model='deepseek-flash', reasoning={'effort':'high'}, input='write' if writing else 'audit', store=False,
            text={'format':format})).encode(),
        headers={'Content-Type':'application/json','Authorization':'Bearer '+os.environ['FORMALIZATION_RELAY_CAPABILITY']})
    try:
        with urllib.request.urlopen(request, timeout=10) as response:
            assert json.load(response)['status'] == 'completed'
    except urllib.error.HTTPError as error:
        if not writing and error.code == 503:
            outage = True
            return None
        raise
    assert data['target'] == '${target}'
    reply = dict(inputDigest=data['inputDigest'], sections=[])
    assert data['batch']['final']
    if writing:
        unit, = data['units']
        assert unit['declaration'] == data['target'] and 'rfl' in unit['source']
        statement = 'Adding zero to a natural number leaves it unchanged.'
        reply.update(overview=statement, route=[
            dict(claim='Reduce addition by zero.', declarations=[data['target']]),
            dict(claim='Close the resulting reflexive equality.', declarations=[data['target']]),
        ])
        reply['sections'].append(dict(declaration=data['target'], title='Adding zero', statement=statement,
            summary='Lean reduces the sum to the original number.',
            statementLinks=[dict(text='natural number', lean='Nat')],
            proof=[dict(text='Reflexivity closes the reduced equality.', uses=unit['mustCite'], lean=['rfl'], links=[])]))
    else:
        assert data['schema'].endswith('-audit-input.v1')
        goals, = data['stepGoals']
        reply.update(summary='The explanation agrees with the Lean proof.',
            overview=dict(verdict='consistent', explanation=''), route=dict(verdict='consistent', explanation=''))
        reply['sections'].append(dict(declaration=data['target'],
            statement=dict(verdict='faithful', explanation=''), summary=dict(verdict='faithful', explanation=''),
            steps=[dict(verdict='justified', explanation='', goals='unrecorded' if g is None else 'consistent')
                for g in goals['steps']], omissions=[]))
    return reply
`,
  );
  gateway.listen(0, '127.0.0.1');
  await once(gateway, 'listening');
  const address = gateway.address();
  assert(address && typeof address === 'object');

  const invoke = async (data: string) => {
    const child = spawn(binary, ['__web-explanation-worker'], { cwd: root, env, timeout: 120_000 });
    let stdout = '';
    let stderr = '';
    child.stdout.setEncoding('utf8').on('data', chunk => (stdout += chunk));
    child.stderr.setEncoding('utf8').on('data', chunk => (stderr += chunk));
    child.stdin.end(data);
    const [status] = await once(child, 'close');
    if (gatewayError) throw gatewayError;
    assert(!stdout.includes(secret) && !stderr.includes(secret), 'Worker exposed its bearer token');
    const messages = stdout
      .trim()
      .split('\n')
      .filter(Boolean)
      .map(line => {
        const message = parseExplanationMessage(line);
        assert(message, `Web dispatcher rejected a worker line: ${line.slice(0, 1000)}`);
        return message;
      });
    return { status, messages, diagnostic: stdout + stderr };
  };

  const malformed = await invoke('{');
  assert.equal(malformed.status, 1, malformed.diagnostic);
  assert.deepEqual(malformed.messages, [{ type: 'result', status: 'error', reason: 'explanation_input_invalid' }]);
  assert.deepEqual(requests, []);

  const input: WorkerExplanationInput = {
    id: randomUUID(),
    proof,
    target,
    language: 'en',
    environment: 'standard',
    model: 'deepseek-flash',
    effort: 'high',
    apiKey: secret,
    provider: {
      id: 'sub2api',
      name: 'Disposable provider',
      baseUrl: `http://127.0.0.1:${address.port}/v1`,
      harness: 'codex',
      execution: { executable },
    },
    maxRunSeconds: 90,
    maxTotalTokens: 50,
    maxRoundsPerBatch: 1,
    auditors: 1,
  };
  const phases = ({ messages }: Awaited<ReturnType<typeof invoke>>) => [
    ...new Set(messages.flatMap(message => (message.type === 'progress' ? [message.progress.phase] : []))),
  ];
  const assertApproved = ({ status, messages, diagnostic }: Awaited<ReturnType<typeof invoke>>) => {
    assert.equal(status, 0, diagnostic);
    const result = messages.at(-1);
    const state = path.join(scratch, 'explanation/run/state.json');
    const feedback = fs.existsSync(state) ? JSON.parse(fs.readFileSync(state, 'utf8')).error : '';
    const fixtureErrors = fs
      .globSync('explanation/run/batches/**/fixture-error', { cwd: scratch })
      .map(file => fs.readFileSync(path.join(scratch, file), 'utf8'));
    assert(
      result?.type === 'result' && result.status === 'approved',
      [diagnostic, feedback, ...fixtureErrors].filter(Boolean).join('\n'),
    );
    const { evidence, markdown } = verifyExplanationEvidence(result.evidence, input);
    assert.equal(evidence.outline.goalStates?.status, 'complete');
    assert(
      evidence.outline.units.some(unit => unit.name === target && unit.goals?.tactics.some(t => t.tactic === 'rfl')),
    );
    assert.match(markdown, /Reflexivity closes the reduced equality/);
  };

  const completed = await invoke(JSON.stringify(input));
  assertApproved(completed);
  assert.deepEqual(phases(completed), ['preparing', 'extracting', 'writing', 'auditing', 'finishing']);
  assert.deepEqual(requests.splice(0), ['write', 'audit']);

  fs.rmSync(path.join(scratch, 'explanation'), { recursive: true });
  failAudits = true;
  const stopped = await invoke(JSON.stringify(input));
  const checkpointResult = stopped.messages.at(-1);
  assert.equal(stopped.status, 0, stopped.diagnostic);
  assert(
    checkpointResult?.type === 'result' &&
      checkpointResult.status === 'error' &&
      checkpointResult.reason === 'informalization_role_retries_exhausted' &&
      checkpointResult.checkpoint,
    stopped.diagnostic.slice(0, 4000),
  );
  assert(phases(stopped).includes('retrying'));
  assert.deepEqual(requests.splice(0), ['write', 'audit', 'audit', 'audit']);

  fs.rmSync(path.join(scratch, 'explanation'), { recursive: true });
  failAudits = false;
  const resumed = await invoke(JSON.stringify({ ...input, checkpoint: checkpointResult.checkpoint }));
  assertApproved(resumed);
  assert.deepEqual(phases(resumed), ['preparing', 'auditing', 'finishing']);
  assert.deepEqual(requests, ['audit']);
  console.log(
    'The native Web explanation worker compiled Lean and the Web host accepted both the approved evidence and the auditor recovery checkpoint.',
  );
} finally {
  if (gateway.listening) {
    await new Promise<void>(resolve => gateway.close(() => resolve()));
  }
  fs.rmSync(root, { recursive: true, force: true });
}
