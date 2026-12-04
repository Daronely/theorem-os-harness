import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { nativeRoleFixture } from '../tests/helpers/nativeRoleFixture';
import preset from '../resources/formalization-replay/preset.json';

const localTemp = '/data/lzh/default-storage/tmp';
const tmp = process.env.TMPDIR || (fs.existsSync(localTemp) ? localTemp : os.tmpdir());
const temp = fs.realpathSync(fs.mkdtempSync(path.join(tmp, 'theoremos-native-formalization-review-')));
const read = (file: string) => JSON.parse(fs.readFileSync(file, 'utf8'));
try {
  const binary = path.join(temp, 'bin/theorem-os');
  fs.mkdirSync(path.dirname(binary));
  fs.copyFileSync(process.env.THEOREMOS_TEST_CLI || path.resolve('target/release/theorem-os'), binary);
  const { executable, profile } = nativeRoleFixture(
    path.join(temp, 'peer'),
    `
preset = json.loads(${JSON.stringify(JSON.stringify(preset))})
def answer(data, params):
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
`,
  );
  const toolchain = path.join(os.homedir(), '.elan/toolchains/leanprover--lean4---v4.36.0/bin');
  const envFile = path.join(temp, 'math.env');
  fs.writeFileSync(envFile, '');
  const env = {
    ...process.env,
    PATH: `${toolchain}:/usr/bin:/bin`,
    DEEPSCIENTIST_MATH_ENV_FILE: envFile,
    SUB2API_WESTLAKE_API_KEY: 'fixture-credential',
  };
  const invoke = (...args: string[]) => {
    const result = spawnSync(binary, args, { cwd: temp, encoding: 'utf8', env, timeout: 180_000 });
    assert.equal(result.status, 0, [result.error?.message, result.stderr, result.stdout].filter(Boolean).join('\n'));
    return JSON.parse(result.stdout);
  };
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
} finally {
  fs.rmSync(temp, { recursive: true, force: true });
}
