import assert from 'node:assert/strict';
import { execFile } from 'node:child_process';
import fs from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { promisify } from 'node:util';

const root = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'theoremos-native-cli-proof-')));
const binary = path.resolve(process.env.THEOREMOS_TEST_CLI ?? 'target/release/theorem-os');
const agent = path.join(root, 'agent.py');
const profile = path.join(root, 'profile');
const work = path.join(root, 'work');
const source = path.join(root, 'goal.lean');
const task = path.join(root, 'task.md');
const output = path.join(root, 'result.json');
const secret = 'fixture-native-cli-bearer';
const model = 'fixture-proof';
let requests = 0;
const server = http.createServer(async (request, response) => {
  try {
    assert.equal(request.url, '/v1/responses');
    assert.equal(request.headers.authorization, 'Bearer ' + secret);
    const bytes = [];
    for await (const chunk of request) bytes.push(chunk);
    const body = JSON.parse(Buffer.concat(bytes).toString());
    assert.equal(body.model, model);
    requests++;
    response.setHeader('Content-Type', 'application/json');
    response.end(JSON.stringify({ status: 'completed', usage: { input_tokens: 3, output_tokens: 1, total_tokens: 4 } }));
  } catch (error) {
    response.writeHead(500).end(String(error));
  }
});

try {
  await new Promise<void>(resolve => server.listen(0, '127.0.0.1', resolve));
  const address = server.address();
  assert(address && typeof address === 'object');
  fs.mkdirSync(profile);
  fs.writeFileSync(source, 'theorem cliFixture : True := by sorry\n');
  fs.writeFileSync(task, 'Prove the frozen cliFixture declaration.\n');
  fs.writeFileSync(agent, `#!/usr/bin/python3
import json, os, pathlib, subprocess, sys, urllib.error, urllib.request
assert 'FIXTURE_PROOF_KEY' not in os.environ
assert os.environ['FIXTURE_PROOF_CAPABILITY'] != '${secret}'
prompt = sys.stdin.read()
assert 'cliFixture' in prompt and 'lake env lean' in prompt
project = pathlib.Path('/workspace/generated/problem')
assert project.is_dir()
request = urllib.request.Request(os.environ['FIXTURE_PROOF_URL'] + '/responses',
    data=json.dumps(dict(model=sys.argv[1], reasoning={'effort':'high'}, input='fixture')).encode(),
    headers={'Content-Type':'application/json','Authorization':'Bearer '+os.environ['FIXTURE_PROOF_CAPABILITY']})
with urllib.request.urlopen(request, timeout=10) as result:
    assert json.load(result)['usage']['total_tokens'] == 4
try:
    urllib.request.urlopen(request, timeout=10)
    raise AssertionError('budget must reject the second request')
except urllib.error.HTTPError as error:
    assert error.code == 403 and b'math_total_token_limit' in error.read()
(project / 'Submission.lean').write_text('theorem cliFixture : True := by trivial\\n')
try:
    check = subprocess.run(['lake', 'env', 'lean', 'Submission.lean'], cwd=project, capture_output=True)
    if check.returncode != 0:
        pathlib.Path('/workspace/fixture-lean-error').write_bytes(check.stdout + check.stderr)
        sys.exit(check.returncode)
except OSError as error:
    pathlib.Path('/workspace/fixture-lean-error').write_text(str(error))
    raise
`);
  fs.chmodSync(agent, 0o700);
  fs.writeFileSync(path.join(profile, 'cli.json'), JSON.stringify({
    schema: 'theorem-os.cli-harness.v1', executable: agent, args: ['{model}', '{effort}'],
    efforts: ['high'], prompt: 'stdin', session: { mode: 'fresh' }, output: { format: 'text' },
    sealedRole: {
      runtime: { interpreter: '/usr/bin/python3' },
      provider: { wireApi: 'responses', baseUrl: `http://127.0.0.1:${address.port}/v1`, apiKeyEnvironment: 'FIXTURE_PROOF_KEY' },
      client: { baseUrlEnvironment: 'FIXTURE_PROOF_URL', apiKeyEnvironment: 'FIXTURE_PROOF_CAPABILITY' },
    },
  }));
  const exec = promisify(execFile);
  const run = (...args: string[]) => exec(binary, args, {
    cwd: root, timeout: 30_000,
    env: {
      ...process.env,
      PATH: `${path.join(os.homedir(), '.elan/toolchains/leanprover--lean4---v4.36.0/bin')}:/usr/bin:/bin`,
      FIXTURE_PROOF_KEY: secret,
      DEEPSCIENTIST_MATH_ENV_FILE: path.join(root, 'empty.env'),
    },
  });
  await run('bootstrap-lean-task', '--environment', 'standard', '--source', source, '--workspace', work, '--task-file', task);
  const manifest = JSON.parse((await run('build', '--native-only', '--state-root', path.join(root, 'build'))).stdout);
  const args = ['run', '--workspace', work, '--task-file', task, '--output', output, '--build-manifest', manifest.buildManifestRef, '--no-explanations'];
  const binding = ['--harness', 'cli', '--harness-profile', profile, '--model', model];
  await run(...args, ...binding, '--max-total-tokens', '4', '--startup-only');
  await run(...args, '--resume');
  const report = JSON.parse(fs.readFileSync(output, 'utf8'));
  assert.equal(report.status, 'evaluated_passed');
  assert.equal(report.evaluator.status, 'passed');
  assert.equal(report.tokenBudget.reportedTotalTokens, 4);
  assert.equal(requests, 1);
  await run(...args, '--resume');
  assert.equal(requests, 1);
  console.log('The sealed proof CLI resumed its frozen profile, enforced the provider budget, and passed Lean acceptance.');
} catch (error) {
  for (const key of ['stdout', 'stderr'] as const) {
    if (error && typeof error === 'object' && key in error) console.error(error[key]);
  }
  if (fs.existsSync(output)) console.error(fs.readFileSync(output, 'utf8'));
  const diagnostic = path.join(output + '.runtime', 'worktree', 'fixture-lean-error');
  if (fs.existsSync(diagnostic)) console.error(fs.readFileSync(diagnostic, 'utf8'));
  throw error;
} finally {
  server.close();
  fs.rmSync(root, { recursive: true, force: true });
}
