import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import preset from '../resources/formalization-replay/preset.json';
import { readFormalizationArtifact } from '../src/math/formalization';
import { parseLibraryPack } from '../src/math/libraryPacks';
import { nativeRoleFixture } from '../tests/helpers/nativeRoleFixture';

const packages = process.env.THEOREMOS_TEST_LEAN436_PACKAGES;
assert(packages, 'Set THEOREMOS_TEST_LEAN436_PACKAGES to the pinned Mathlib package tree.');
const localTemp = '/data/lzh/default-storage/tmp';
const tmp = process.env.TMPDIR || (fs.existsSync(localTemp) ? localTemp : os.tmpdir());
const temp = fs.realpathSync(fs.mkdtempSync(path.join(tmp, 'theoremos-formalize-library-')));

try {
  const bin = path.join(temp, 'bin/theorem-os');
  fs.mkdirSync(path.dirname(bin));
  fs.copyFileSync(process.env.THEOREMOS_TEST_CLI ?? path.resolve('target/release/theorem-os'), bin);
  const envFile = path.join(temp, 'formalize.env');
  fs.writeFileSync(envFile, `DEEPSCIENTIST_MATH_TRUSTED_CACHE_ROOTS=${packages}\n`);
  const lean = path.join(os.homedir(), '.elan/toolchains/leanprover--lean4---v4.36.0/bin');
  const env = {
    ...process.env,
    PATH: `${lean}:/usr/bin:/bin`,
    DEEPSCIENTIST_MATH_ENV_FILE: envFile,
    SUB2API_WESTLAKE_API_KEY: 'fixture-credential',
  };
  const invoke = (status: number, ...args: string[]) => {
    const result = spawnSync(bin, args, { cwd: temp, env, encoding: 'utf8', timeout: 600_000 });
    assert.equal(result.status, status, result.error?.message ?? result.stderr + result.stdout);
    return JSON.parse(result.stdout);
  };
  const { executable, profile } = nativeRoleFixture(
    path.join(temp, 'peer'),
    `
preset = json.loads(${JSON.stringify(JSON.stringify(preset))})
def answer(data, params):
    schema = params.get('outputSchema')
    if 'planningRound' in data:
        plan = preset['plan']
        plan['spans'][0].update(text=data['statement'], end=len(data['statement']))
        plan['objects'][0]['description'] = 'A natural number imported from the project library.'
        plan['conclusions'] = [dict(plan['conclusions'][0], mathematics=data['statement'],
            targetNames=['libraryTarget'])]
        return plan
    if 'caseId' in data:
        snapshot = data['observation']['snapshot']
        review = preset['reviews']['repair']
        review.update(caseId=data['caseId'], inputDigest=schema['properties']['inputDigest']['const'],
            summary='Addition commutes with the imported number.')
        for c in review['correspondences']:
            c.update(originalFragment=data['original'], candidateFragment=data['candidate'],
                explanation='Both claims say that addition commutes with the imported number.')
        review['fidelity'] = {
            'policy': data['fidelityPolicy'],
            'targets': [dict(targetName=t['name'], originalFragment=data['original'],
                sourceClaim=t['context']['type'], candidateClaim=t['context']['type'],
                hypothesisScope='No hypotheses.', quantifierOrder='For every natural number.',
                binderIds=[b['id'] for b in t['context']['bindings']['binders']],
                conclusionDependencies=t['context']['bindings']['conclusionDependencies']) for t in snapshot['targets']],
            'sourceContract': {'source': snapshot['source'],
                'pairs': [dict(candidateTarget=t['name'], referenceTarget=t['name']) for t in snapshot['targets']]}}
        return review
    if 'snapshotDigest' in data:
        return dict(snapshotDigest=data['snapshotDigest'], mathematics='Addition commutes with the imported number.',
            assumptions=[], definitions=['The natural number is imported.'],
            targets=[dict(name=t['name'], mathematics=t['context']['type']) for t in data['targets']])
    assert 'import Submission.Library.FixtureOuter' in pathlib.Path('ROLE.md').read_text()
    result = dict(source='import Submission.Library.FixtureOuter\\ntheorem libraryTarget (n : Nat) : fixtureOuter + n = n + fixtureOuter := by sorry\\n',
        coverage=[dict(originalText=data['statement'], targetNames=['libraryTarget'], explanation='Imported natural number.')],
        assumptions=[], assumptionsExplanation='No assumptions.', definitionsExplanation='The number is imported.')
    if schema is not None:
        return result
    pathlib.Path('OUTPUT.json.tmp').write_text(json.dumps(result))
    pathlib.Path('OUTPUT.json.tmp').rename('OUTPUT.json')
`,
  );
  const packFile = path.join(temp, 'library.json');
  const module = (name: string, source: string) => ({
    file: `Submission/Library/${name}.lean`,
    source,
    origin: { kind: 'upstream', repository: 'fixture-library', commit: 'a'.repeat(40), file: `${name}.lean` },
  });
  const base = module('FixtureBase', 'def fixtureBase : Nat := 1\n');
  const outer = module(
    'FixtureOuter',
    'import Submission.Library.FixtureBase\ndef fixtureOuter : Nat := fixtureBase\n',
  );
  const unused = module('FixtureUnused', 'def fixtureUnused : Nat := 2\n');
  const referenceModule = module('FixtureReference', 'def fixtureReference : Nat := 1\n');
  const schema = 'theorem-os.library-pack.v1';
  fs.writeFileSync(packFile, JSON.stringify({ schema, modules: [outer, base, unused, referenceModule] }));
  const { file, digest } = invoke(
    0,
    'library-catalog',
    'build',
    '--pack',
    packFile,
    '--id',
    'fixture/library',
    '--revision',
    'v1',
    '--environment',
    'mathlib',
    '--output',
    path.join(temp, 'catalog'),
  );
  const { buildManifestRef } = invoke(0, 'build', '--native-only', '--state-root', path.join(temp, 'build'));
  const statement = path.join(temp, 'task.md');
  fs.writeFileSync(statement, 'For every natural number n, prove that addition with the imported number commutes.');
  const prepare = (dir: string, ...extra: string[]) =>
    invoke(
      0,
      'formalize',
      '--phase',
      'prepare',
      '--directory',
      dir,
      '--problem',
      'library',
      '--task-file',
      statement,
      '--environment',
      'mathlib',
      '--build-manifest',
      buildManifestRef,
      '--codex',
      executable,
      '--profile',
      profile,
      '--max-rounds',
      '1',
      '--library-catalog',
      file,
      '--library-catalog-sha256',
      digest,
      ...extra,
    );
  const dir = path.join(temp, 'case');
  prepare(dir);
  const run = invoke(0, 'formalize', '--phase', 'run', '--directory', dir);
  assert.equal(run.status, 'approved');
  const approved = readFormalizationArtifact(path.join(dir, 'artifact'));
  assert.deepEqual(
    parseLibraryPack(approved.compilation.diagnostics.libraryPack)
      .modules.map(m => m.file)
      .sort(),
    [base.file, outer.file],
  );
  const workspace = path.join(dir, 'workspace');
  const receipt = JSON.parse(fs.readFileSync(path.join(workspace, 'active-problem.json'), 'utf8'));
  assert.deepEqual(Object.keys(receipt.libraryPack.files).sort(), [base.file, outer.file]);
  const project = receipt.projectRoot;
  assert.equal(fs.readFileSync(path.join(project, base.file), 'utf8'), base.source);
  assert.equal(fs.existsSync(path.join(project, unused.file)), false);

  const reference = path.join(temp, 'reference.lean');
  const pairs = path.join(temp, 'reference-pairs.json');
  fs.writeFileSync(
    reference,
    'import Submission.Library.FixtureReference\ntheorem referenceTarget (n : Nat) : fixtureReference + n = n + fixtureReference := by sorry\n',
  );
  fs.writeFileSync(pairs, JSON.stringify([{ candidateTarget: 'libraryTarget', referenceTarget: 'referenceTarget' }]));
  const independent = path.join(temp, 'independent');
  prepare(independent, '--reference-file', reference, '--reference-pairs', pairs, '--reference-provenance', 'fixture');
  assert.equal(invoke(0, 'formalize', '--phase', 'run', '--directory', independent).status, 'approved');
  const independentArtifact = readFormalizationArtifact(path.join(independent, 'artifact'));
  const comparison = independentArtifact.workflow?.reference;
  assert.equal(comparison?.status, 'established');
  assert(comparison && 'libraryPack' in comparison);
  assert.deepEqual(
    parseLibraryPack(comparison.libraryPack)
      .modules.map(m => m.file)
      .sort(),
    [base.file, outer.file, referenceModule.file],
  );
  assert.deepEqual(
    parseLibraryPack(independentArtifact.compilation.diagnostics.libraryPack)
      .modules.map(m => m.file)
      .sort(),
    [base.file, outer.file],
  );

  const changed = path.join(temp, 'changed');
  prepare(changed);
  fs.chmodSync(file, 0o600);
  fs.appendFileSync(file, ' ');
  const rejected = invoke(2, 'formalize', '--phase', 'run', '--directory', changed);
  assert.match(rejected.error, /math_library_catalog_changed/);
  assert.equal(fs.existsSync(path.join(changed, 'artifact')), false);
  assert.equal(invoke(0, 'formalize', '--phase', 'run', '--directory', dir).status, 'approved');
  assert.equal(invoke(0, 'formalize', '--phase', 'run', '--directory', independent).status, 'approved');
  console.log(
    'Installed Rust formalization checked the catalog closure and independent reference, bootstrapped the selected modules, and rejected a changed release.',
  );
} finally {
  fs.rmSync(temp, { recursive: true, force: true });
}
