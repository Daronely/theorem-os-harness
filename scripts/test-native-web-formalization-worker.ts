import assert from 'node:assert/strict';
import { execFileSync, spawn } from 'node:child_process';
import { randomUUID } from 'node:crypto';
import { once } from 'node:events';
import fs from 'node:fs';
import { createServer } from 'node:http';
import os from 'node:os';
import path from 'node:path';
import type { WorkerFormalizationAuditInput } from '../apps/web/formalizationAuditTypes';
import { webFormalizationLimits, type WorkerFormalizationInput } from '../apps/web/formalizationTypes';
import { verifyWebFormalizationEvidence } from '../apps/web/formalizations';
import { parseFormalizationMessage } from '../apps/web/runner';
import type { DirectFormalizationEvidence } from '../src/math/formalization';
import { assertFormalizationAuditResult, formalizationAuditAspects } from '../src/math/formalizationAudit';
import { LEAN_STATEMENT_CONTEXT_PROTOCOL } from '../src/math/leanStatementSemantic';
import { nativeRoleFixture } from '../tests/helpers/nativeRoleFixture';
import preset from '../resources/formalization-replay/preset.json';

const localTemp = '/data/lzh/default-storage/tmp';
const tmp = process.env.TMPDIR || (fs.existsSync(localTemp) ? localTemp : os.tmpdir());
// Leave room for the host relay's nested Unix socket under TMPDIR.
const root = fs.realpathSync(fs.mkdtempSync(path.join(tmp, 'tmos-form-')));
const secret = 'disposable-web-formalization-key';
const target = 'webFormalizationFixture';
const original = 'For every natural number n, prove n + 0 = n.';
const source = `theorem ${target} (n : Nat) : n + 0 = n := by sorry\n`;
const candidate = {
  source,
  assumptions: ['n is a natural number'],
  assumptionsExplanation: 'The input has no additional hypotheses.',
  definitionsExplanation: 'Addition and zero have their ordinary meanings on natural numbers.',
  coverage: [{ originalText: original, targetNames: [target], explanation: 'The theorem states the given equality.' }],
};
const review = {
  verdict: 'approved',
  summary: 'The compiled statement matches the input.',
  checks: Object.fromEntries(formalizationAuditAspects.map(aspect => [aspect, true])),
  issues: [],
};
const deliveries: string[] = [];
const budgetProbeId = randomUUID();
const revisionId = randomUUID();
let planTokens = 4;
let firstReviewer: (() => void) | undefined;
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
    if (payload.input === 'audit') {
      assert.equal(payload.text.format.type, 'json_schema');
      assert.ok(payload.text.format.schema.properties.checks);
    } else if (payload.input === 'native-schema') {
      assert.equal(payload.text.format.type, 'json_schema');
      assert.ok(payload.text.format.schema.properties.source);
    } else {
      assert.ok(['file', 'plan', 'generate', 'backtranslate', 'compare'].includes(payload.input));
      assert.equal(payload.text, undefined);
    }
    deliveries.push(payload.input);
    if (payload.input === 'compare') {
      // Do not release the first verdict until the second reviewer has reached its own relay.
      if (firstReviewer) {
        const release = firstReviewer;
        firstReviewer = undefined;
        release();
      } else {
        await new Promise<void>((resolve, reject) => {
          const timer = setTimeout(() => reject(new Error('The reviewer requests did not overlap')), 5_000);
          firstReviewer = () => {
            clearTimeout(timer);
            resolve();
          };
        });
      }
    }
    // Distinguish relay usage from the fixture app-server's 3-input, 1-output token event.
    const totalTokens = payload.input === 'plan' ? planTokens : 4;
    const inputTokens = payload.input === 'audit' ? 1 : 2;
    response.writeHead(200, { 'Content-Type': 'application/json' });
    response.end(
      JSON.stringify({
        id: 'resp-fixture',
        status: 'completed',
        usage: { input_tokens: inputTokens, output_tokens: totalTokens - inputTokens, total_tokens: totalTokens },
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
  // The child Lean verifier must use the worker's own frozen environment file.
  const fixtureHome = path.join(root, 'home');
  const unexpectedEnv = path.join(fixtureHome, '.config/deepscientist-math/math.env');
  fs.mkdirSync(unexpectedEnv, { recursive: true });
  const env = {
    PATH: `${path.join(lean, 'bin')}:${tools}`,
    TMPDIR: scratch,
    HOME: fixtureHome,
    DEEPSCIENTIST_MATH_ENV_FILE: unexpectedEnv,
    DEEPSCIENTIST_MATH_TRUSTED_ELAN_ROOTS: lean,
    THEOREMOS_WORKER_BUILD_NATIVE: buildIndex,
  };
  execFileSync('/bin/sh', ['-c', '! command -v bun && ! command -v node'], { env });
  fs.writeFileSync(
    buildIndex,
    execFileSync(binary, ['build', '--native-only', '--state-root', path.join(root, 'build')], { cwd: root, env }),
  );

  const { executable } = nativeRoleFixture(
    path.join(root, 'peer'),
    `
preset = json.loads(${JSON.stringify(JSON.stringify(preset))})
def independent_answer(role, data, schema):
    if role == 'plan':
        return preset['plan']
    if role == 'generate':
        return preset['candidates'][1 if data['problemId'] == ${JSON.stringify(revisionId)} else 2]
    if role == 'backtranslate':
        return dict(preset['translations']['repair'], snapshotDigest=data['snapshotDigest'],
            targets=[dict(name=t['name'], mathematics=t['context']['type']) for t in data['targets']])
    snapshot = data['observation']['snapshot']
    review = preset['reviews']['revision' if 'n + 0 = 0' in snapshot['source'] else 'repair']
    review['caseId'] = data['caseId']
    review['inputDigest'] = schema['properties']['inputDigest']['const']
    for correspondence in review['correspondences']:
        correspondence.update(originalFragment=data['original'], candidateFragment=data['candidate'])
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

def answer(data, params):
    audit = data.get('schema') == 'theorem-os.formalization-audit-input.v1'
    schema = params.get('outputSchema')
    role = ('plan' if 'planningRound' in data else 'generate' if 'plan' in data
        else 'compare' if 'caseId' in data else 'backtranslate' if 'snapshotDigest' in data else None)
    if audit:
        assert set(data) == {'schema', 'model', 'effort', 'original', 'source', 'snapshot'}
        assert data['original'] == ${JSON.stringify(original)}
        assert data['source'] == ${JSON.stringify(source)}
        assert data['snapshot']['targets'][0]['name'] == ${JSON.stringify(target)}
        assert 'checks' in schema['properties']
    elif role is None:
        assert data['statement'] == ${JSON.stringify(original)}
        assert data['round'] == 1
        assert schema is None or 'source' in schema['properties']
    payload = dict(model='deepseek-flash', reasoning={'effort':'high'}, store=False,
        input='audit' if audit else role or ('file' if schema is None else 'native-schema'))
    if schema is not None:
        format = dict(type='json_schema', name='codex_output_schema', strict=True, schema=schema)
        payload['text'] = {'format': format}
    request = urllib.request.Request('http://127.0.0.1:18888/v1/responses',
        data=json.dumps(payload).encode(),
        headers={'Content-Type':'application/json','Authorization':'Bearer '+os.environ['FORMALIZATION_RELAY_CAPABILITY']})
    with urllib.request.urlopen(request, timeout=10) as response:
        assert json.load(response)['status'] == 'completed'
    if role == 'plan' and data['problemId'] == ${JSON.stringify(budgetProbeId)}:
        try:
            urllib.request.urlopen(request, timeout=10)
            raise AssertionError('Relay sent a second request after using the budget')
        except urllib.error.HTTPError as error:
            assert error.code == 403 and b'math_total_token_limit' in error.read()
    if audit:
        return json.loads(${JSON.stringify(JSON.stringify(review))})
    candidate = (json.dumps(independent_answer(role, data, json.loads(pathlib.Path('OUTPUT.schema.json').read_text())))
        if role is not None else ${JSON.stringify(JSON.stringify(candidate))})
    if schema is None:
        staging = pathlib.Path('OUTPUT.json.tmp')
        staging.write_text(candidate)
        staging.replace('OUTPUT.json')
        return None
    return json.loads(candidate)
`,
  );
  gateway.listen(0, '127.0.0.1');
  await once(gateway, 'listening');
  const address = gateway.address();
  assert(address && typeof address === 'object');

  const defaults: Omit<WorkerFormalizationInput, 'id'> = {
    original,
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
    maxTotalTokens: 10_000,
    maxRounds: 1,
    maxPlanningRounds: 0,
    reviewers: webFormalizationLimits.reviewers,
    contextProtocol: LEAN_STATEMENT_CONTEXT_PROTOCOL,
    reviewMode: 'direct',
  };
  const invoke = async (input: WorkerFormalizationInput | WorkerFormalizationAuditInput, expectedStatus = 0) => {
    const worker = spawn(binary, ['__web-formalization-worker'], { cwd: root, env, timeout: 120_000 });
    let stdout = '';
    let stderr = '';
    worker.stdout.setEncoding('utf8').on('data', chunk => (stdout += chunk));
    worker.stderr.setEncoding('utf8').on('data', chunk => (stderr += chunk));
    worker.stdin.end(JSON.stringify(input) + '\n');
    const [status] = await once(worker, 'close');
    if (gatewayError) throw gatewayError;
    assert(!stdout.includes(secret) && !stderr.includes(secret), 'Worker exposed its bearer token');
    assert.equal(status, expectedStatus, stdout + stderr);
    const messages = stdout
      .trim()
      .split('\n')
      .filter(Boolean)
      .map(line => {
        const message = parseFormalizationMessage(line);
        assert(message, `Web dispatcher rejected a worker line: ${line.slice(0, 1000)}`);
        return message;
      });
    return messages;
  };
  const generate = async (input: WorkerFormalizationInput) => {
    const messages = await invoke(input);
    const result = messages.at(-1);
    assert(result?.type === 'result' && result.status === 'approved', JSON.stringify(result));
    assert.deepEqual(
      [...new Set(messages.flatMap(message => (message.type === 'progress' ? [message.progress.phase] : [])))],
      ['preparing', 'generating', 'compiling', 'finishing'],
    );
    assert(
      messages.some(
        message =>
          message.type === 'progress' && message.progress.phase === 'finishing' && message.progress.tokens === 4,
      ),
      'Missing token usage for the completed generation turn',
    );
    const steps = messages.flatMap(message =>
      message.type === 'activity' && message.activity.type === 'step' ? [message.activity.step] : [],
    );
    assert.deepEqual(
      steps.map(step => {
        if (step.step === 'role') return [step.step, step.role, step.state, step.round];
        if (step.step === 'compile') return [step.step, step.state, step.round];
        return [step.step, step.round];
      }),
      [
        ['role', 'generate', 'started', 1],
        ['role', 'generate', 'finished', 1],
        ['compile', 'started', 1],
        ['compile', 'passed', 1],
        ['approved', 1],
      ],
    );
    const { id, environment, model, effort, maxRounds, maxRunSeconds, maxTotalTokens, contextProtocol, reviewMode } =
      input;
    const now = new Date().toISOString();
    const formalization = {
      id,
      original,
      environment,
      model,
      effort,
      maxRounds,
      maxRunSeconds,
      maxTotalTokens,
      contextProtocol,
      reviewMode,
      status: 'review' as const,
      createdAt: now,
      updatedAt: now,
    };
    return verifyWebFormalizationEvidence(result.evidence, formalization);
  };
  let auditEvidence: DirectFormalizationEvidence | undefined;
  for (const outputDelivery of ['native-schema', undefined] as const) {
    const evidence = await generate({ ...defaults, id: randomUUID(), outputDelivery });
    assert.equal(evidence.schema, 'theorem-os.formalization-evidence.v4');
    assert.equal(evidence.request.outputDelivery, outputDelivery ?? 'file');
    assert.equal(evidence.sessions[0].usage?.inputTokens, 2);
    assert.equal(evidence.compilation.exitCode, 0);
    assert.equal(evidence.proofVerified, false);
    assert.deepEqual(
      evidence.targets.map(declaration => declaration.name),
      [target],
    );
    assert.equal(evidence.snapshot.source, source);
    auditEvidence = evidence;
  }
  assert(auditEvidence);
  const { environment, model, effort, apiKey, provider, maxRunSeconds, maxTotalTokens } = defaults;
  const auditInput = {
    operation: 'audit',
    id: auditEvidence.request.problemId,
    original,
    environment,
    model,
    effort,
    apiKey,
    provider,
    maxRunSeconds,
    maxTotalTokens,
    evidence: auditEvidence,
  } satisfies WorkerFormalizationAuditInput;
  const messages = await invoke(auditInput);
  const result = messages.at(-1);
  assert(result?.type === 'audit-result', JSON.stringify(messages));
  assert.deepEqual(result.result.review, review);
  assertFormalizationAuditResult(auditEvidence, result.result);
  assert(!auditEvidence.sessions.some(session => session.threadId === result.result.session.threadId));
  assert.deepEqual(
    messages.filter(message => message.type === 'audit-progress'),
    [{ type: 'audit-progress', tokens: 4 }],
  );
  assert.equal(result.result.session.usage.inputTokens, 1);
  assert.equal(result.result.session.usage.outputTokens, 3);
  assert.equal(result.result.session.usage.totalTokens, 4);

  const exhausted = await invoke({ ...auditInput, maxTotalTokens: 4 }, 1);
  assert.deepEqual(exhausted.at(-1), { type: 'audit-error', reason: 'formalization_audit_token_limit' });
  assert.deepEqual(
    exhausted.filter(message => message.type === 'audit-progress'),
    [{ type: 'audit-progress', tokens: 4 }],
  );

  const mismatched = await invoke({ ...auditInput, id: randomUUID() }, 1);
  assert.deepEqual(mismatched, [{ type: 'audit-error', reason: 'formalization_audit_binding_mismatch' }]);

  const independent = {
    ...defaults,
    id: randomUUID(),
    original: preset.plan.spans[0].text,
    maxPlanningRounds: 2,
    reviewMode: undefined,
  };
  const independentMessages = await invoke(independent);
  const resultV3 = independentMessages.at(-1);
  assert(resultV3?.type === 'result' && resultV3.status === 'approved', JSON.stringify(resultV3));
  const {
    id,
    original: statement,
    environment: leanEnvironment,
    model: modelId,
    effort: modelEffort,
    maxRounds,
    maxRunSeconds: seconds,
    maxTotalTokens: budget,
    maxPlanningRounds,
    contextProtocol,
  } = independent;
  const now = new Date().toISOString();
  const evidenceV3 = verifyWebFormalizationEvidence(resultV3.evidence, {
    id,
    original: statement,
    environment: leanEnvironment,
    model: modelId,
    effort: modelEffort,
    maxRounds,
    maxRunSeconds: seconds,
    maxTotalTokens: budget,
    maxPlanningRounds,
    contextProtocol,
    status: 'review',
    createdAt: now,
    updatedAt: now,
  });
  assert.equal(evidenceV3.schema, 'theorem-os.formalization-evidence.v3');
  assert.equal(evidenceV3.compilation.exitCode, 0);
  assert.deepEqual(
    evidenceV3.sessions.map(session => session.role),
    ['plan', 'generate', 'backtranslate', 'compare', 'compare'],
  );
  const compiled = independentMessages.findIndex(message => message.type === 'compiled');
  const reviewing = independentMessages.findIndex(
    message => message.type === 'progress' && message.progress.phase === 'reviewing',
  );
  assert(compiled >= 0 && reviewing > compiled, 'The compiled candidate should arrive before independent review');
  assert.deepEqual(deliveries, [
    'native-schema',
    'file',
    'audit',
    'audit',
    'plan',
    'generate',
    'backtranslate',
    'compare',
    'compare',
  ]);

  const rejected = await invoke({ ...independent, id: revisionId });
  const rejection = rejected.find(
    message =>
      message.type === 'activity' && message.activity.type === 'step' && message.activity.step.step === 'revision',
  );
  assert(rejection?.type === 'activity' && rejection.activity.type === 'step');
  assert(rejection.activity.step.step === 'revision' && rejection.activity.step.stage === 'round');
  assert.match(rejection.activity.step.text, /^formalization_semantic_changes_requested:/);
  assert.deepEqual(rejected.at(-1), {
    type: 'result',
    status: 'exhausted',
    reason: 'formalization_rounds_exhausted',
  });

  planTokens = 10_000;
  const beforeExhaustion = deliveries.length;
  const exhaustedPlan = await invoke({ ...independent, id: budgetProbeId });
  assert.deepEqual(exhaustedPlan.at(-1), {
    type: 'result',
    status: 'exhausted',
    reason: 'formalization_token_limit',
  });
  assert.equal(deliveries.length, beforeExhaustion + 1);
  assert.equal(deliveries.at(-1), 'plan');
  console.log(
    'The native Web formalization worker compiled statements with Lean, ran the independent panel in parallel, and enforced provider budgets for authoring and audit.',
  );
} finally {
  if (gateway.listening) await new Promise<void>(resolve => gateway.close(() => resolve()));
  fs.rmSync(root, { recursive: true, force: true });
}
