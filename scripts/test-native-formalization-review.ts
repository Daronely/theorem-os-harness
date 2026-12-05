import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { execFile, spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { createServer } from 'node:http';
import { promisify } from 'node:util';
import { nativeRoleFixture } from '../tests/helpers/nativeRoleFixture';
import preset from '../resources/formalization-replay/preset.json';
import structuredContract from '../rust/cli/src/formal_eval/review/structured.json';
import { canonicalMathJson } from '../src/math/mathRuntimeIo';

const localTemp = '/data/lzh/default-storage/tmp';
const tmp = process.env.TMPDIR || (fs.existsSync(localTemp) ? localTemp : os.tmpdir());
const temp = fs.realpathSync(fs.mkdtempSync(path.join(tmp, 'theoremos-native-formalization-review-')));
const read = (file: string) => JSON.parse(fs.readFileSync(file, 'utf8'));
try {
  const binary = path.join(temp, 'bin/theorem-os');
  fs.mkdirSync(path.dirname(binary));
  fs.copyFileSync(process.env.THEOREMOS_TEST_CLI || path.resolve('target/release/theorem-os'), binary);
  const answers = `
preset = json.loads(${JSON.stringify(JSON.stringify(preset))})
def answer(data, params):
    if params.get('outputSchema') is not None:
        return role_reply(data, params)
    assert not pathlib.Path('OUTPUT.json').exists()
    schema = json.loads(pathlib.Path('OUTPUT.schema.json').read_text())
    reply = role_reply(data, dict(params, outputSchema=schema))
    pathlib.Path('OUTPUT.json.tmp').write_text(json.dumps(reply))
    pathlib.Path('OUTPUT.json.tmp').rename('OUTPUT.json')
def role_reply(data, params):
    assert 'PRIVATE_REFERENCE' not in json.dumps(data)
    assert 'PRIVATE_LABEL' not in json.dumps(data)
    schema = params['outputSchema']['properties']
    if 'snapshotDigest' in schema:
        assert 'original' not in data and 'privateProofCanary' not in data['source']
        translation = preset['translations']['repair']
        translation['snapshotDigest'] = schema['snapshotDigest']['const']
        translation['targets'] = [dict(name=t['name'], mathematics=t['context']['type']) for t in data['targets']]
        return translation
    case_id, input_digest = schema['caseId']['const'], schema['inputDigest']['const']
    review = preset['reviews']['repair']
    if 'observation' not in data:
        checks = {k: 'faithful' for k in ('domains', 'assumptions', 'definitions', 'conclusions')}
        return dict(schema='theorem-os.formalization-semantic-review.v1', caseId=case_id,
            inputDigest=input_digest, verdict='approved', summary='Synthetic direct review.', checks=checks)
    assert data['caseId'] == case_id and data['fidelityPolicy'] == 'task-preserving-v2'
    if data['role'] == 'primary' and total == 4:
        return {'caseId': case_id}
    if data['role'] == 'primary':
        assert 'previous role output' in json.dumps(params['input'])
    snapshot = data['observation']['snapshot']
    assert 'privateProofCanary' not in snapshot['source']
    review.update(caseId=case_id, inputDigest=input_digest)
    for c in review['correspondences']:
        c.update(originalFragment=data['original'], candidateFragment='Nat')
        if data['role'] == 'primary' and c['aspect'] == 'conclusions':
            c.update(relation='equivalent', forwardArgument='Reflexive equality in the same scope.',
                reverseArgument='Reflexive equality in the same scope.')
    review['fidelity'] = {
        'policy': data['fidelityPolicy'],
        'targets': [dict(targetName=t['name'], originalFragment=data['original'],
            sourceClaim=t['context']['type'], candidateClaim=t['context']['type'],
            hypothesisScope='Natural number binder.', quantifierOrder='For every natural number.',
            binderIds=[b['id'] for b in t['context']['bindings']['binders']],
            conclusionDependencies=t['context']['bindings']['conclusionDependencies']) for t in snapshot['targets']],
        'sourceContract': {'source': snapshot['source'],
            'pairs': [dict(candidateTarget=t['name'], referenceTarget=t['name']) for t in snapshot['targets']]}}
    return review
`;
  const { executable, profile } = nativeRoleFixture(path.join(temp, 'peer'), answers);
  const toolchain = path.join(os.homedir(), '.elan/toolchains/leanprover--lean4---v4.36.0/bin');
  const envFile = path.join(temp, 'math.env');
  fs.writeFileSync(envFile, '');
  const env = {
    ...process.env,
    PATH: `${toolchain}:/usr/bin:/bin`,
    DEEPSCIENTIST_MATH_ENV_FILE: envFile,
    SUB2API_WESTLAKE_API_KEY: 'fixture-credential',
  };
  const invokeWithEnv = (runtimeEnv: NodeJS.ProcessEnv, ...args: string[]) => {
    const result = spawnSync(binary, args, { cwd: temp, encoding: 'utf8', env: runtimeEnv, timeout: 180_000 });
    assert.equal(result.status, 0, [result.error?.message, result.stderr, result.stdout].filter(Boolean).join('\n'));
    return JSON.parse(result.stdout);
  };
  const invoke = (...args: string[]) => invokeWithEnv(env, ...args);
  const input = path.join(temp, 'PRIVATE_LABEL_SOURCE.jsonl');
  const bundle = path.join(temp, 'bundle');
  const provenance = path.join(temp, 'provenance.json');
  fs.writeFileSync(
    input,
    JSON.stringify({
      id: 'disposable',
      sourceFamily: 'synthetic',
      split: 'test',
      kind: 'synthetic',
      label: 'correct',
      original: 'For each natural number n, n equals itself.',
      header: '',
      candidate: 'theorem proposed (n : Nat) : n = n := by exact privateProofCanary\n',
      reference: 'PRIVATE_REFERENCE',
      labelProvenance: 'PRIVATE_LABEL',
    }) + '\n',
  );
  fs.writeFileSync(
    provenance,
    JSON.stringify({
      name: 'Disposable native online formalization review',
      kind: 'synthetic-fixture',
      labelProvenance: 'Handwritten protocol test.',
      sourceToolchain: 'leanprover/lean4:v4.36.0',
    }),
  );
  const { buildManifestRef } = invoke('build', '--native-only', '--state-root', path.join(temp, 'build'));
  const evaluate = (...args: string[]) => invoke('evaluate-formalization', '--directory', bundle, ...args);
  evaluate('--phase', 'prepare', '--format', 'normalized', '--input', input, '--provenance', provenance);
  for (const version of ['v1', 'v2']) {
    const run = path.join(temp, version);
    const common = [
      '--phase',
      'review',
      '--execution',
      'model',
      '--run-directory',
      run,
      '--environment',
      'standard',
      '--profile',
      profile,
      '--codex',
      executable,
      '--build-manifest',
      buildManifestRef,
    ];
    const report = evaluate(...common, ...(version === 'v1' ? ['--protocol', 'v1'] : []));
    assert.equal(report.schema, `theorem-os.formalization-review-run-result.${version}`);
    assert.equal(report.status, 'complete');
    assert.equal(report.modelInvoked, true);
    assert.equal(report.unknownCases, 0);
    const before = read(path.join(run, 'state.json'));
    const request = read(path.join(run, 'request.json'));
    assert(before.attempts.every((attempt: any) => attempt.isolationReceipt.input === 'read-only'));
    if (version === 'v2') {
      assert.equal(request.configuration.contextProtocol, 'kernel-v3');
      assert.equal(report.compilationObserved, false);
      assert.equal(report.statementObservations.elaborated, 1);
      assert.equal(report.recheckedCases, 1);
      assert.deepEqual(
        before.attempts.map((attempt: any) => attempt.role),
        ['primary', 'backtranslate', 'recheck'],
      );
      const primary = before.attempts[0];
      assert.equal(primary.turns.length, 2);
      assert.equal(primary.usage.totalTokens, 8);
      assert.equal(primary.turns[0].usage.totalTokens, 4);
      assert.equal(primary.outputFeedback.length, 1);
      assert.equal(new Set(before.attempts.map((attempt: any) => attempt.threadId)).size, 3);
      const caseId = Object.keys(before.receipts)[0];
      const receipt = read(path.join(run, 'receipts', `${caseId}.json`));
      assert.equal(receipt.verdict, 'approved');
      assert.equal(read(path.join(run, 'fidelity', caseId, 'primary/comparison.json')).status, 'established');
    } else {
      assert.equal(before.attempts.length, 1);
    }
    const reopened = evaluate(...common);
    assert.equal(reopened.requestDigest, report.requestDigest);
    assert.deepEqual(read(path.join(run, 'state.json')), before);
  }
  console.log(
    'Installed Rust formalization review records blind v1 and v2 decisions, corrects and rechecks v2 roles, and reopens completed reviews.',
  );
  for (const protocol of ['kernel-v1', 'kernel-v2', 'kernel-v3'] as const) {
    const run = path.join(temp, `v2-file-${protocol}`);
    const request = read(path.join(temp, 'v2/request.json'));
    const digest = (text: string) => createHash('sha256').update(text).digest('hex');
    const review = [
      structuredContract.instructions[protocol].review,
      structuredContract.fidelityInstructions['task-preserving-v2'],
    ].join('\n');
    // Older file-delivery runs froze the role instructions without the native response prefix.
    request.configuration.contextProtocol = protocol;
    request.outputDelivery = 'file';
    request.instructions = {
      backtranslate: digest(structuredContract.instructions[protocol].backtranslate),
      primary: digest(review),
      recheck: digest(review),
    };
    const frozen = canonicalMathJson(request);
    fs.mkdirSync(run);
    fs.writeFileSync(path.join(run, 'request.json'), frozen, { mode: 0o400 });
    const report = evaluate(
      '--phase',
      'review',
      '--execution',
      'model',
      '--run-directory',
      run,
      '--environment',
      'standard',
      '--profile',
      profile,
      '--codex',
      executable,
      '--build-manifest',
      buildManifestRef,
    );
    assert.equal(report.status, 'complete');
    assert.equal(report.requestDigest, digest(frozen));
    assert.equal(report.unknownCases, 0);
    const saved = read(path.join(run, 'state.json'));
    assert.deepEqual(
      saved.attempts.map((attempt: any) => attempt.role),
      ['primary', 'backtranslate', 'recheck'],
    );
    assert.equal(saved.attempts[0].outputFeedback.length, 1);
    assert.equal(fs.readFileSync(path.join(run, 'request.json'), 'utf8'), frozen);
    console.log(`Installed Rust formalization review resumes the original v2 file-delivery request with ${protocol}.`);
  }
  const legacyBundle = path.join(temp, 'lean48-bundle');
  const legacyToolchain = 'leanprover/lean4:v4.8.0';
  const legacyRevision = 'b5eba595428809e96f3ed113bc7ba776c5f801ac';
  fs.writeFileSync(
    provenance,
    JSON.stringify({
      ...read(provenance),
      sourceToolchain: legacyToolchain,
      sourceMathlibRevision: legacyRevision,
    }),
  );
  fs.writeFileSync(
    input,
    JSON.stringify({
      ...read(input),
      header: 'import Mathlib.Mathport.Rename\n',
    }) + '\n',
  );
  invoke(
    'evaluate-formalization',
    '--directory',
    legacyBundle,
    '--phase',
    'prepare',
    '--format',
    'normalized',
    '--input',
    input,
    '--provenance',
    provenance,
  );
  const reviewLegacy = (environment: string, runtimeEnv: NodeJS.ProcessEnv) => {
    const run = path.join(temp, `lean48-${environment}`);
    const args = [
      'evaluate-formalization',
      '--directory',
      legacyBundle,
      '--phase',
      'review',
      '--execution',
      'model',
      '--environment',
      environment,
      '--run-directory',
      run,
      '--profile',
      profile,
      '--codex',
      executable,
      '--build-manifest',
      buildManifestRef,
    ];
    const report = invokeWithEnv(runtimeEnv, ...args);
    const state = read(path.join(run, 'state.json'));
    const caseId = Object.keys(state.receipts)[0];
    const observation = read(path.join(run, 'observations', `${caseId}.json`));
    const receipt = read(path.join(run, 'receipts', `${caseId}.json`));
    assert.equal(report.status, 'complete');
    return { run, args, report, state, caseId, observation, receipt };
  };
  const mismatch = reviewLegacy('standard', env);
  assert.equal(mismatch.observation.environment.compatibility, 'mismatch');
  assert.equal(mismatch.observation.status, 'unavailable');
  assert.equal(mismatch.receipt.verdict, 'unknown');
  assert.equal(mismatch.report.unknownCases, 1);
  assert.equal(mismatch.state.attempts.length, 0);
  if (process.argv.includes('--lean-4.8')) {
    const legacyBin = path.join(os.homedir(), '.elan/toolchains/leanprover--lean4---v4.8.0/bin');
    assert(process.env.DEEPSCIENTIST_MATH_TRUSTED_CACHE_ROOTS, 'Provide the Lean 4.8 Lake packages cache.');
    const legacyEnv = { ...env, PATH: `${legacyBin}:/usr/bin:/bin` };
    for (const environment of ['auto', 'mathlib-4.8']) {
      const { run, args, report, state, caseId, observation, receipt } = reviewLegacy(environment, legacyEnv);
      assert.equal(observation.environment.environment, 'mathlib-4.8');
      assert.equal(observation.environment.mathlibRevision, legacyRevision);
      assert.equal(observation.environment.compatibility, 'matched');
      assert.equal(observation.status, 'elaborated', observation.diagnostics);
      assert.equal(receipt.verdict, 'approved', JSON.stringify(receipt));
      assert.equal(report.statementObservations.elaborated, 1);
      assert.equal(report.recheckedCases, 1);
      assert.equal(report.unknownCases, 0);
      assert.equal(state.attempts.length, 3);
      assert.equal(read(path.join(run, 'fidelity', caseId, 'primary/comparison.json')).status, 'established');
      assert.equal(invokeWithEnv(legacyEnv, ...args).requestDigest, report.requestDigest);
      assert.deepEqual(read(path.join(run, 'state.json')), state);
    }
    console.log('Installed Rust formalization review elaborates and rechecks pinned Lean 4.8 statements.');
  }
  const cliProfile = path.join(temp, 'cli-profile');
  const program = path.join(temp, 'review.py');
  const secret = 'local-review-fixture-credential';
  fs.mkdirSync(cliProfile);
  fs.writeFileSync(
    program,
    `#!/usr/bin/python3
import json, os, pathlib, sys, urllib.request, uuid
${answers}
model, effort, mode, *argument = sys.argv[1:]
identity = pathlib.Path('/profile/session')
reported = mode == 'report' or (mode == 'resume' and identity.read_text().startswith('reported-'))
if mode in ('start', 'report'):
    assert not identity.exists()
    if reported:
        assert not argument
    session = 'reported-' + str(uuid.uuid4()) if reported else argument[0]
    identity.write_text(session)
    total = 4
else:
    session = argument[0]
    assert identity.read_text() == session
    assert not pathlib.Path('OUTPUT.json').exists()
    total = 8
prompt = sys.stdin.read()
assert 'REVIEW_FIXTURE_KEY' not in os.environ
body = json.dumps(dict(model=model, reasoning=dict(effort=effort), input='fixture')).encode()
request = urllib.request.Request(os.environ['REVIEW_GATEWAY'] + '/responses', data=body, headers={
    'Content-Type': 'application/json', 'Authorization': 'Bearer ' + os.environ['REVIEW_CAPABILITY']})
with urllib.request.urlopen(request, timeout=10) as response:
    assert json.load(response)['status'] == 'completed'
data = json.loads(pathlib.Path('INPUT.json').read_text())
schema = json.loads(pathlib.Path('OUTPUT.schema.json').read_text())
reply = role_reply(data, {'outputSchema': schema, 'input': prompt})
pathlib.Path('OUTPUT.json.tmp').write_text(json.dumps(reply))
pathlib.Path('OUTPUT.json.tmp').rename('OUTPUT.json')
if reported:
    print(json.dumps({'type':'progress','detail':'x' * 4096, 'session': {'id': '-ignored'}}))
    print(json.dumps({'type':'session','session':{'id':session}}), end='')
`,
    { mode: 0o700 },
  );
  let calls = 0;
  const server = createServer(async (req, response) => {
    try {
      assert.equal(req.url, '/v1/responses');
      assert.equal(req.headers.authorization, `Bearer ${secret}`);
      const chunks = [];
      for await (const chunk of req) chunks.push(chunk);
      const body = JSON.parse(Buffer.concat(chunks).toString());
      assert.equal(body.model, 'local-review');
      assert.deepEqual(body.reasoning, { effort: 'high' });
      calls++;
      response.writeHead(200, { 'Content-Type': 'application/json' });
      response.end(
        JSON.stringify({ status: 'completed', usage: { input_tokens: 3, output_tokens: 1, total_tokens: 4 } }),
      );
    } catch (error) {
      response.writeHead(500).end(String(error));
    }
  });
  await new Promise<void>((resolve, reject) => {
    server.once('error', reject);
    server.listen(0, '127.0.0.1', resolve);
  });
  try {
    const address = server.address();
    assert(address && typeof address === 'object');
    const makeProfile = (reported: boolean) =>
      fs.writeFileSync(
        path.join(cliProfile, 'cli.json'),
        JSON.stringify({
          schema: 'theorem-os.cli-harness.v1',
          executable: program,
          efforts: ['high'],
          args: ['{model}', '{effort}'],
          session: reported
            ? { mode: 'reported', startArgs: ['report'], resumeArgs: ['resume', '{sessionId}'] }
            : { mode: 'generated', startArgs: ['start', '{sessionId}'], resumeArgs: ['resume', '{sessionId}'] },
          ...(reported && {
            output: {
              format: 'jsonl',
              sessionId: { field: '/session/id', when: { field: '/type', value: 'session' } },
            },
          }),
          sealedRole: {
            runtime: { interpreter: '/usr/bin/python3' },
            provider: {
              wireApi: 'responses',
              baseUrl: `http://127.0.0.1:${address.port}/v1`,
              apiKeyEnvironment: 'REVIEW_FIXTURE_KEY',
            },
            client: { baseUrlEnvironment: 'REVIEW_GATEWAY', apiKeyEnvironment: 'REVIEW_CAPABILITY' },
          },
        }),
      );
    const exec = promisify(execFile);
    for (const version of ['v1', 'v2']) {
      makeProfile(version === 'v2');
      const run = path.join(temp, `cli-${version}`);
      const args = [
        'evaluate-formalization',
        '--directory',
        bundle,
        '--phase',
        'review',
        '--execution',
        'model',
        '--run-directory',
        run,
        '--environment',
        'standard',
        '--build-manifest',
        buildManifestRef,
      ];
      const cli = async (extra: string[]) => {
        try {
          const { stdout } = await exec(binary, [...args, ...extra], {
            cwd: temp,
            env: { ...env, REVIEW_FIXTURE_KEY: secret },
            timeout: 120_000,
          });
          return JSON.parse(stdout);
        } catch (error) {
          const result = error as { stdout?: string; stderr?: string };
          throw new Error(`${result.stderr ?? ''}\n${result.stdout ?? ''}`, { cause: error });
        }
      };
      const report = await cli([
        '--protocol',
        version,
        '--harness',
        'cli',
        '--harness-profile',
        cliProfile,
        '--harness-executable',
        program,
        '--model',
        'local-review',
        '--effort',
        'high',
      ]);
      assert.equal(report.status, 'complete');
      assert.equal(report.adapter, 'cli');
      assert.equal(report.unknownCases, 0);
      const state = read(path.join(run, 'state.json'));
      const primary = state.attempts[0];
      assert.equal(primary.usage.totalTokens, version === 'v2' ? 8 : 4);
      if (version === 'v2') {
        assert.equal(primary.turns.length, 2);
        assert.match(primary.threadId, /^reported-/u);
        assert.equal(primary.outputFeedback.length, 1);
        assert.equal(report.recheckedCases, 1);
        assert.equal(new Set(state.attempts.map((attempt: any) => attempt.threadId)).size, 3);
      }
      const before = calls;
      assert.equal((await cli([])).requestDigest, report.requestDigest);
      assert.deepEqual(read(path.join(run, 'state.json')), state);
      assert.equal(calls, before);
    }
    assert.equal(calls, 5);
    console.log(
      'Installed Rust review ran both protocols with a Responses CLI, including correction in the same reported session and receipt reuse.',
    );
  } finally {
    await new Promise<void>(resolve => server.close(() => resolve()));
  }
} finally {
  fs.rmSync(temp, { recursive: true, force: true });
}
