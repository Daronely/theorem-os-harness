import assert from 'node:assert/strict';
import { createHash, randomUUID } from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { readFormalizationArtifact } from '../src/math/formalization';
import { getLeanTaskEnvironment } from '../src/math/leanTaskEnvironment';
import { nativeRoleFixture } from '../tests/helpers/nativeRoleFixture';
import preset from '../resources/formalization-replay/preset.json';

const localTemp = '/data/lzh/default-storage/tmp';
const tmp = process.env.TMPDIR || (fs.existsSync(localTemp) ? localTemp : os.tmpdir());
const temp = fs.realpathSync(fs.mkdtempSync(path.join(tmp, 'theoremos-native-formalize-')));
try {
  const binary = path.join(temp, 'bin/theorem-os');
  fs.mkdirSync(path.dirname(binary));
  fs.copyFileSync(process.env.THEOREMOS_TEST_CLI || path.resolve('target/release/theorem-os'), binary);
  const { executable, profile } = nativeRoleFixture(
    path.join(temp, 'peer'),
    `
preset = json.loads(${JSON.stringify(JSON.stringify(preset))})
def answer(data, params):
    assert 'goldReference' not in json.dumps([data, params])
    schema = params.get('outputSchema')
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
`,
  );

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
    ...(mathlib ? ['mathlib', 'retrieval1', 'retrieval2', 'retrieval3'] : []),
  ];
  for (const problem of problems) {
    const retrievalVersion = problem.startsWith('retrieval') ? Number(problem.at(-1)) : 0;
    const dir = path.join(temp, problem);
    const task = path.join(temp, `${problem}.txt`);
    const referenceFile = path.join(temp, `${problem}.lean`);
    const hasReference = problem === 'reference' || problem === 'reference-mismatch';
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
      problem === 'mathlib' || retrievalVersion ? 'mathlib' : 'standard',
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
    } else if (problem === 'independent' || hasReference || retrievalVersion) {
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
} finally {
  fs.rmSync(temp, { recursive: true, force: true });
}
