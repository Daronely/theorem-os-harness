import assert from 'node:assert/strict';
import { createHash, randomUUID } from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { execFile, spawnSync } from 'node:child_process';
import { createServer } from 'node:http';
import { promisify } from 'node:util';
import { readFormalizationArtifact } from '../src/math/formalization';
import { getLeanTaskEnvironment } from '../src/math/leanTaskEnvironment';
import { canonicalMathJson, mathDigest } from '../src/math/mathRuntimeIo';
import { nativeRoleFixture } from '../tests/helpers/nativeRoleFixture';
import preset from '../resources/formalization-replay/preset.json';

const localTemp = '/data/lzh/default-storage/tmp';
const tmp = process.env.TMPDIR || (fs.existsSync(localTemp) ? localTemp : os.tmpdir());
const temp = fs.realpathSync(fs.mkdtempSync(path.join(tmp, 'theoremos-native-formalize-')));
try {
  const binary = path.join(temp, 'bin/theorem-os');
  fs.mkdirSync(path.dirname(binary));
  fs.copyFileSync(process.env.THEOREMOS_TEST_CLI || path.resolve('target/release/theorem-os'), binary);
  const answers = `
preset = json.loads(${JSON.stringify(JSON.stringify(preset))})
def answer(data, params):
    assert 'goldReference' not in json.dumps([data, params])
    schema = params.get('outputSchema')
    if data.get('protocol') == 'lean-refutation-v1':
        assert set(data) == {'schema', 'protocol', 'snapshotDigest', 'source', 'sourceSha256',
            'environment', 'toolchain', 'targets', 'universeInstantiation'}
        assert set(data['targets'][0]) == {'name', 'type'}
        proof = 'by intro h; exact (by decide : 0 + 1 ≠ 0) (h 0)' if 'n + 1 = n' in data['source'] else 'by decide'
        return {'snapshotDigest': data['snapshotDigest'], 'summary': 'Probe at n = 0',
            'refutations': [dict(target='left', opens=[], proof=proof, explanation='Set n = 0.'),
                            dict(target='right', opens=[], proof='by sorry', explanation='Forbidden proof.')]}
    if 'planningRound' in data:
        assert 'taskKind' in schema['properties']
        assert 'retrieval' not in data
        plan = preset['plan']
        if data['problemId'].startswith('reference'):
            statement = data['statement']
            plan['spans'][0].update(text=statement, end=len(statement))
            plan['conclusions'][0]['mathematics'] = 'For all n : Nat, n = 0 + n.'
        if data['problemId'].startswith('retrieval'):
            plan['objects'][0]['leanType'] = 'Nat UnresolvedFixtureUniverse'
        return plan
    if 'caseId' in data:
        snapshot = data['observation']['snapshot']
        review = preset['reviews']['repair']
        review['caseId'] = data['caseId']
        review['inputDigest'] = schema['properties']['inputDigest']['const']
        for c in review['correspondences']:
            c.update(originalFragment=data['original'], candidateFragment=data['candidate'])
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
    if 'snapshotDigest' in data:
        result = preset['translations']['repair']
        result['snapshotDigest'] = data['snapshotDigest']
        result['targets'] = [dict(name=t['name'], mathematics=t['context']['type']) for t in data['targets']]
        return result
    if data['problemId'] == 'statement':
        assert schema is None
        result = preset['candidates'][2]
        result.update(
            source='def formalizedQuestion : Prop := ∀ n : Nat, n + 0 = n\\ntheorem formalizedQuestionCheck : _root_.formalizedQuestion := by sorry\\n',
            coverage=[dict(originalText=data['statement'], targetNames=['formalizedQuestionCheck'], explanation='The question remains open.')])
        pathlib.Path('OUTPUT.json.tmp').write_text(json.dumps(result))
        pathlib.Path('OUTPUT.json.tmp').rename('OUTPUT.json')
        return None
    if 'plan' not in data:
        assert schema is None
    else:
        assert 'source' in schema['properties']
    def submit(result):
        if schema is not None:
            return result
        pathlib.Path('OUTPUT.json.tmp').write_text(json.dumps(result))
        pathlib.Path('OUTPUT.json.tmp').rename('OUTPUT.json')
        return None
    if data['problemId'] == 'direct':
        assert data['statement'].strip() in params['input'][0]['text']
        if data['round'] == 1:
            return submit(preset['candidates'][0])
        assert 'formalization_elaboration_failed' in data['feedback']
    if data['problemId'] == 'missing-target':
        if data['round'] == 1:
            return submit(dict(preset['candidates'][2], source='def emptyCandidate : Nat := 0\\n'))
        assert 'formalization_targets_missing' in data['feedback']
        assert 'formalization_targets_missing' in params['input'][0]['text']
    if data['problemId'].startswith('reference'):
        result = preset['candidates'][2]
        result['source'] = result['source'].replace('n + 0 = n', 'n = 0 + n')
        result['coverage'][0]['originalText'] = data['statement']
        return submit(result)
    if data['problemId'] == 'refute':
        result = preset['candidates'][2]
        if data['round'] == 1:
            result['source'] = result['source'].replace('n + 0 = n', 'n + 1 = n', 1)
        else:
            assert 'formalization_refuted: Lean proved the negation of left' in data['feedback']
        return submit(result)
    if data['problemId'] in ('older', 'older-tampered'):
        result = preset['candidates'][2]
        if data['round'] == 1:
            result['source'] = result['source'].replace('n + 0 = n', 'n + 0 = Nat.add n 0')
        else:
            assert 'formalization_compatibility_names_unavailable: Nat.add' in data['feedback'], data['feedback']
        return submit(result)
    if data['problemId'].startswith('retrieval'):
        version = int(data['problemId'][-1])
        packet = data['retrieval']
        assert packet['schema'] == 'theorem-os.formalization-retrieval.v' + str(version)
        assert packet['planDigest'] == data['planDigest']
        assert packet['queries'][0]['query'] == 'Nat'
        assert any(h['qualifiedName'] == 'Nat.fixtureDeclaration' and
            h['sourceFile'] == '.lake/packages/mathlib/Mathlib/Fixture.lean' and
            len(h['sourceSha256']) == 64 for h in packet['hints'])
        if version > 1:
            symbols = packet['librarySymbols']['symbols']
            assert [x['name'] for x in symbols] == ['Nat', 'UnresolvedFixtureUniverse']
            assert symbols[0]['exists'] and not symbols[1]['exists']
        if version == 3:
            assert len(packet['queries']) == 1
            assert packet['omittedObjectQueries'][0]['name'] == 'UnresolvedFixtureUniverse'
    if data['problemId'] == 'mathlib' or data['problemId'].startswith('retrieval'):
        assert pathlib.Path('/opt/lean-packages/mathlib/Mathlib.lean').is_file()
        result = preset['candidates'][2]
        result['source'] = 'import Mathlib.Data.Nat.Basic\\n' + result['source']
        return submit(result)
    return submit(preset['candidates'][2])
`;
  const { executable, profile } = nativeRoleFixture(path.join(temp, 'peer'), answers);

  const toolchain = path.join(os.homedir(), '.elan/toolchains/leanprover--lean4---v4.36.0/bin');
  const envFile = path.join(temp, 'formalize.env');
  const mathlib = process.env.THEOREMOS_TEST_FORMALIZE_MATHLIB;
  fs.writeFileSync(envFile, mathlib ? `DEEPSCIENTIST_MATH_TRUSTED_CACHE_ROOTS=${mathlib}\n` : '');
  const env = {
    ...process.env,
    PATH: `${toolchain}:/usr/bin:/bin`,
    DEEPSCIENTIST_MATH_ENV_FILE: envFile,
    SUB2API_WESTLAKE_API_KEY: 'fixture-credential',
  };
  const command = (expectedCode: number, ...args: string[]) => {
    const result = spawnSync(binary, args, { cwd: temp, encoding: 'utf8', env, timeout: mathlib ? 600_000 : 120_000 });
    assert.equal(
      result.status,
      expectedCode,
      [result.error?.message, result.stderr, result.stdout].filter(Boolean).join('\n'),
    );
    return JSON.parse(result.stdout);
  };
  const invoke = (...args: string[]) => command(0, ...args);
  const { buildManifestRef } = invoke('build', '--native-only', '--state-root', path.join(temp, 'build'));
  const namesFile = path.join(temp, 'names.txt');
  fs.writeFileSync(namesFile, 'Nat\nEq\n');
  const referencePairs = path.join(temp, 'reference-pairs.json');
  fs.writeFileSync(
    referencePairs,
    JSON.stringify([
      { candidateTarget: 'left', referenceTarget: 'goldReferenceLeft' },
      { candidateTarget: 'right', referenceTarget: 'goldReferenceRight' },
    ]),
  );
  const retrievalWorkspace = path.join(temp, 'lookup');
  const corpus = path.join(temp, 'corpus.json');
  let corpusSourceSha256 = '';
  if (mathlib) {
    fs.mkdirSync(retrievalWorkspace);
    for (const [file, content] of Object.entries(getLeanTaskEnvironment('mathlib').files))
      fs.writeFileSync(path.join(retrievalWorkspace, file), content);
    const sources = path.join(retrievalWorkspace, '.lake/packages/mathlib/Mathlib');
    fs.mkdirSync(sources, { recursive: true });
    const source = 'namespace Nat\ntheorem fixtureDeclaration : True := by trivial\nend Nat\n';
    fs.writeFileSync(path.join(sources, 'Fixture.lean'), source);
    corpusSourceSha256 = createHash('sha256').update(source).digest('hex');
    invoke('freeze-retrieval', '--workspace', retrievalWorkspace, '--scope', 'mathlib', '--output', corpus);
  }
  const problems = [
    'direct',
    'missing-target',
    'statement',
    'independent',
    'reference',
    'reference-mismatch',
    'older',
    'older-tampered',
    ...(mathlib ? ['mathlib', 'retrieval1', 'retrieval2', 'retrieval3', 'refute'] : []),
  ];
  for (const problem of problems) {
    const retrievalVersion = problem.startsWith('retrieval') ? Number(problem.at(-1)) : 0;
    const dir = path.join(temp, problem);
    const task = path.join(temp, `${problem}.txt`);
    const referenceFile = path.join(temp, `${problem}.lean`);
    const hasReference = problem === 'reference' || problem === 'reference-mismatch';
    const refute = problem === 'refute';
    if (hasReference)
      fs.writeFileSync(
        referenceFile,
        'theorem goldReferenceLeft (n : Nat) : n = ' +
          (problem === 'reference-mismatch' ? '1 + n' : '0 + n') +
          ' := by sorry\ntheorem goldReferenceRight (n : Nat) : 0 + n = n := by sorry\n',
      );
    const statement = hasReference
      ? 'For every natural number n, prove both n = 0 + n and 0 + n = n.'
      : problem === 'statement'
        ? 'Is n + 0 = n for every natural number n?'
        : preset.request.statement;
    fs.writeFileSync(task, statement);
    const call = (phase: string, ...args: string[]) =>
      invoke('formalize', '--phase', phase, '--directory', dir, ...args);
    call(
      'prepare',
      '--problem',
      problem,
      '--task-file',
      task,
      '--environment',
      problem === 'mathlib' || retrievalVersion || refute ? 'mathlib' : 'standard',
      '--profile',
      profile,
      '--codex',
      executable,
      '--build-manifest',
      buildManifestRef,
      '--max-rounds',
      hasReference ? '1' : '2',
      ...(problem === 'independent' || retrievalVersion ? ['--max-planning-rounds', '1'] : []),
      ...(retrievalVersion ? ['--retrieval-workspace', retrievalWorkspace, '--retrieval-corpus', corpus] : []),
      ...(retrievalVersion > 1 ? ['--retrieval-symbols', 'lean-exact-names-v1'] : []),
      ...(retrievalVersion > 2 ? ['--retrieval-queries', 'lean-resolved-objects-v1'] : []),
      ...(problem.startsWith('older')
        ? ['--compatibility-names', namesFile, '--compatibility-provenance', 'fixture']
        : []),
      ...(problem === 'statement' ? ['--statement-only'] : []),
      ...(refute ? ['--falsification', 'lean-refutation-v1', '--max-refutation-seconds', '120'] : []),
      ...(hasReference
        ? [
            '--reference-file',
            referenceFile,
            '--reference-pairs',
            referencePairs,
            '--reference-provenance',
            'reference fixture',
            '--max-reference-seconds',
            '20',
          ]
        : []),
    );
    if (problem === 'older-tampered') {
      const frozen = path.join(dir, 'compatibility-names.txt');
      fs.chmodSync(frozen, 0o600);
      fs.appendFileSync(frozen, 'Nat.add\n');
      const rejected = command(2, 'formalize', '--phase', 'run', '--directory', dir);
      assert.equal(rejected.status, 'stopped');
      assert.equal(rejected.error, 'formalization_compatibility_names_changed');
      assert(!fs.existsSync(path.join(dir, 'artifact')));
      continue;
    }
    if (problem === 'reference-mismatch') {
      const rejected = command(2, 'formalize', '--phase', 'run', '--directory', dir);
      assert.equal(rejected.status, 'exhausted');
      assert.equal(rejected.error, 'formalization_reference_not_established');
      assert(!fs.existsSync(path.join(dir, 'artifact')));
      continue;
    }
    const result = call('run');
    assert.equal(result.status, 'approved');
    const stateFile = path.join(dir, 'state.json');
    const state = JSON.parse(fs.readFileSync(stateFile, 'utf8'));
    assert(state.sessions.every((record: any) => record.isolationReceipt?.input === 'read-only'));
    if (refute) {
      const [first, second] = fs
        .readdirSync(dir)
        .filter(name => /^round-[12]-/.test(name))
        .sort();
      const roundTwo = path.join(dir, second);
      const resultFile = path.join(roundTwo, 'refutation-result.json');
      const read = (file: string) => JSON.parse(fs.readFileSync(file, 'utf8'));
      assert.equal(read(path.join(dir, first, 'refutation-result.json')).probes[0].status, 'refuted');
      assert.equal(read(resultFile).probes[0].status, 'not-refuted');
      assert.equal(read(resultFile).rejected[0].reason, 'forbidden token sorry');
      assert.deepEqual(
        state.sessions.filter((session: any) => session.role === 'refute').map((session: any) => session.round),
        [1, 2],
      );
      assert.equal(
        state.sessions.some((session: any) => session.round === 1 && session.role === 'compare'),
        false,
      );
      assert.equal(state.rejectedCandidates.length, 1);

      // Reenter the accepted round before publication using its saved model work.
      // Replacing only the advisory summary must never turn the invalid probe into a veto.
      const altered = read(resultFile);
      altered.probes[0].status = 'refuted';
      fs.writeFileSync(resultFile, canonicalMathJson(altered));
      const generation = state.sessions.find((session: any) => session.round === 2 && session.role === 'generate');
      const inputs = read(path.join(dir, generation.workspace, 'INPUT.json'));
      const planning = state.sessions.find((session: any) => session.round === 2 && session.role === 'plan');
      const planningInput = read(path.join(dir, planning.workspace, 'INPUT.json'));
      fs.renameSync(path.join(dir, 'artifact'), path.join(dir, 'artifact-before-resume'));
      fs.renameSync(path.join(dir, 'workspace'), path.join(dir, 'workspace-before-resume'));
      fs.renameSync(path.join(dir, 'task.md'), path.join(dir, 'task-before-resume.md'));
      fs.writeFileSync(
        stateFile,
        JSON.stringify({
          ...state,
          status: 'running',
          activeRound: {
            directory: second,
            feedback: inputs.feedback,
            previousCandidate: inputs.previousCandidate,
            planning: { round: planningInput.planningRound, feedback: planningInput.feedback },
            elaborationDigest: mathDigest(canonicalMathJson(read(path.join(roundTwo, 'elaboration-result.json')))),
          },
        }),
      );
    }
    if (problem === 'statement') {
      // Restore the filesystem and state left just before the durable artifact rename.
      const active = fs.readdirSync(dir).find(name => name.startsWith('round-'))!;
      const publication = randomUUID();
      const staging = path.join(dir, active, publication);
      const artifact = path.join(dir, 'artifact');
      const evidenceSha256 = createHash('sha256')
        .update(fs.readFileSync(path.join(artifact, 'evidence.json')))
        .digest('hex');
      fs.mkdirSync(staging, { mode: 0o700 });
      fs.renameSync(artifact, path.join(staging, 'artifact'));
      fs.writeFileSync(
        stateFile,
        JSON.stringify({
          ...state,
          status: 'running',
          activeRound: {
            directory: active,
            publication: { directory: publication, evidenceSha256 },
          },
        }),
      );
    }
    const resultAgain = call('run');
    assert.equal(resultAgain.status, 'approved');
    const after = JSON.parse(fs.readFileSync(stateFile, 'utf8'));
    assert.deepEqual(after.sessions, state.sessions);
    const inspected = call('inspect');
    assert.equal(inspected.artifact.valid, true);
    assert.equal(inspected.artifact.proofVerified, false);
    if (problem === 'direct' || problem === 'missing-target') {
      assert.equal(state.rounds, 2);
      assert.deepEqual(inspected.artifact.targets, ['left', 'right']);
    } else if (problem === 'statement') {
      assert.equal(inspected.artifact.statementOnly, true);
      assert.match(fs.readFileSync(result.statementFile, 'utf8'), /^def formalizedQuestion : Prop/);
      assert.doesNotMatch(fs.readFileSync(result.statementFile, 'utf8'), /formalizedQuestionCheck/);
    } else if (problem === 'older') {
      assert.equal(state.rounds, 2);
      assert.doesNotMatch(fs.readFileSync(path.join(dir, 'artifact/Statement.lean'), 'utf8'), /Nat\.add/);
    } else if (problem === 'independent' || hasReference || retrievalVersion || refute) {
      assert.equal(inspected.artifact.reviewAgreement, 'unanimous');
      const evidence = readFormalizationArtifact(path.join(dir, 'artifact')) as any;
      if (retrievalVersion)
        assert(evidence.generation.input.retrieval.hints.some((hint: any) => hint.sourceSha256 === corpusSourceSha256));
      assert.equal(evidence.workflow.reviews.length, 2);
      assert(evidence.workflow.reviews.every((record: any) => record.correspondence.status === 'established'));
      if (hasReference) {
        assert.equal(evidence.workflow.reference.status, 'established');
        assert.equal(evidence.workflow.reference.pairs[0].referenceTarget, 'goldReferenceLeft');
      }
      if (refute) {
        assert(!evidence.sessions.some((receipt: any) => receipt.role === 'refute'));
        const round = fs.readdirSync(dir).find(name => name.startsWith('round-2-'))!;
        const result = JSON.parse(fs.readFileSync(path.join(dir, round, 'refutation-result.json'), 'utf8'));
        assert.equal(result.probes[0].status, 'not-refuted');
      }
    } else {
      assert.match(
        fs.readFileSync(path.join(dir, 'artifact/Statement.lean'), 'utf8'),
        /^import Mathlib.Data.Nat.Basic/,
      );
      assert.equal(state.sessions[0].isolationReceipt.packages.kind, 'sealed');
    }
  }
  console.log(
    'Installed Rust formalize covers Lean failure and repair, statement-only, independent fidelity and reference checks, and resumes approved requests.',
  );
  const genericProfile = path.join(temp, 'cli-profile');
  const agent = path.join(temp, 'formalize-agent.py');
  const credential = 'formalization-fixture-secret';
  fs.mkdirSync(genericProfile);
  fs.writeFileSync(
    agent,
    `#!/usr/bin/python3
import json, os, pathlib, sys, urllib.request
${answers}
model, effort, session = sys.argv[1:]
assert session and 'FORMALIZATION_FIXTURE_KEY' not in os.environ
assert 'OUTPUT.json' in pathlib.Path('ROLE.md').read_text()
assert 'Read the frozen INPUT.json' in sys.stdin.read()
body = json.dumps(dict(model=model, reasoning=dict(effort=effort), input='fixture')).encode()
request = urllib.request.Request(os.environ['GENERIC_CLI_RELAY_URL'] + '/responses', data=body, headers={
    'Content-Type': 'application/json', 'Authorization': 'Bearer ' + os.environ['GENERIC_CLI_RELAY_KEY']})
with urllib.request.urlopen(request, timeout=10) as response:
    assert json.load(response)['status'] == 'completed'
data = json.loads(pathlib.Path('INPUT.json').read_text())
schema = json.loads(pathlib.Path('OUTPUT.schema.json').read_text())
reply = answer(data, {'outputSchema': schema})
pathlib.Path('OUTPUT.json.tmp').write_text(json.dumps(reply))
pathlib.Path('OUTPUT.json.tmp').rename('OUTPUT.json')
`,
    { mode: 0o700 },
  );
  let served = 0;
  const server = createServer(async (req, response) => {
    try {
      assert.equal(req.url, '/v1/responses');
      assert.equal(req.headers.authorization, `Bearer ${credential}`);
      const chunks = [];
      for await (const chunk of req) chunks.push(chunk);
      const request = JSON.parse(Buffer.concat(chunks).toString());
      assert.equal(request.model, 'formalization-fixture');
      assert.deepEqual(request.reasoning, { effort: 'high' });
      assert.equal(request.store, false);
      served++;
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
    fs.writeFileSync(
      path.join(genericProfile, 'cli.json'),
      JSON.stringify({
        schema: 'theorem-os.cli-harness.v1',
        executable: agent,
        args: ['{model}', '{effort}'],
        session: { mode: 'generated', startArgs: ['{sessionId}'], resumeArgs: ['{sessionId}'] },
        efforts: ['high'],
        sealedRole: {
          runtime: { interpreter: '/usr/bin/python3' },
          provider: {
            wireApi: 'responses',
            baseUrl: `http://127.0.0.1:${address.port}/v1`,
            apiKeyEnvironment: 'FORMALIZATION_FIXTURE_KEY',
          },
          client: { baseUrlEnvironment: 'GENERIC_CLI_RELAY_URL', apiKeyEnvironment: 'GENERIC_CLI_RELAY_KEY' },
        },
      }),
    );
    const run = promisify(execFile);
    const call = async (dir: string, phase: string, expected: number, ...args: string[]) => {
      try {
        const { stdout } = await run(binary, ['formalize', '--phase', phase, '--directory', dir, ...args], {
          cwd: temp,
          env: { ...env, FORMALIZATION_FIXTURE_KEY: credential },
          timeout: 120_000,
        });
        assert.equal(expected, 0, stdout);
        return JSON.parse(stdout);
      } catch (error) {
        const result = error as { code?: number; stdout?: string; stderr?: string };
        assert.equal(result.code, expected, `${result.stderr ?? ''}\n${result.stdout ?? ''}`);
        return JSON.parse(result.stdout!);
      }
    };
    for (const limit of [24, 4]) {
      const dir = path.join(temp, `generic-${limit}`);
      await call(
        dir,
        'prepare',
        0,
        '--problem',
        'generic',
        '--task-file',
        path.join(temp, 'independent.txt'),
        '--environment',
        'standard',
        '--review-mode',
        'independent',
        '--build-manifest',
        buildManifestRef,
        '--harness',
        'cli',
        '--harness-profile',
        genericProfile,
        '--harness-executable',
        agent,
        '--model',
        'formalization-fixture',
        '--max-total-tokens',
        String(limit),
      );
      const expected = limit === 4 ? 2 : 0;
      const report = await call(dir, 'run', expected);
      const state = JSON.parse(fs.readFileSync(path.join(dir, 'state.json'), 'utf8'));
      assert.deepEqual(
        state.sessions.map((session: { role: string }) => session.role),
        limit === 4 ? ['plan'] : ['plan', 'generate', 'backtranslate', 'compare', 'compare'],
      );
      assert.equal(report.tokenBudget.reportedTotalTokens, limit === 4 ? 4 : 20);
      assert.equal(report.tokenBudget.enforcement, 'provider-observed-upstream-request-limit');
      assert(
        state.sessions.every(
          (session: { requestUsageAccounting: { reportedRequests: number } }) =>
            session.requestUsageAccounting.reportedRequests === 1,
        ),
      );
      if (limit === 4) {
        assert.equal(report.tokenBudget.reason, 'math_total_token_limit');
      } else {
        assert.equal(report.status, 'approved');
        const evidence = readFormalizationArtifact(path.join(dir, 'artifact'));
        assert.equal(evidence.workflow?.reviews.length, 2);
      }
      const before = served;
      await call(dir, 'run', expected);
      assert.equal(served, before);
    }
    assert.equal(served, 6);
    console.log(
      'Installed Rust formalize ran independent review through a sealed Responses CLI and enforced its saved token budget on resume.',
    );
  } finally {
    await new Promise<void>(resolve => server.close(() => resolve()));
  }
} finally {
  fs.rmSync(temp, { recursive: true, force: true });
}
