import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { workflowHarnessFixture } from '../tests/helpers/workflowHarnessFixture';
import { bindResearchHarness } from '../src/runtime/researchHarness';
import { buildFixture } from '../tests/helpers/formalizationFixture';
import { informalizationFixture, LIB_SOURCE, PROOF_SOURCE } from '../tests/helpers/informalizationFixture';
import { nativeRoleFixture } from '../tests/helpers/nativeRoleFixture';
import { readInformalizationArtifact, readInformalizationRequest } from '../src/math/informalization';

const temp = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'theoremos-native-explanation-')));
const roots: string[] = [];
try {
  const { root, manifest } = buildFixture(temp);
  const f = informalizationFixture(roots),
    dir = path.join(temp, 'native-explanation');
  const bin = process.env.THEOREMOS_TEST_CLI ?? path.resolve('target/release/theorem-os');
  const invoke = (phase: string, args: string[] = [], directory = dir) =>
    spawnSync(
      bin,
      ['__package', path.join(root, 'bin/math.ts'), 'informalize', '--phase', phase, '--directory', directory, ...args],
      {
        env: { ...process.env, PATH: '' },
        encoding: 'utf8',
      },
    );
  const options = [
    '--proof-file',
    path.join(f.project, 'Proof.lean'),
    '--target',
    'double_add_zero',
    '--environment',
    'standard',
    '--build-manifest',
    manifest,
  ];
  const prepared = invoke('prepare', options);
  assert.equal(prepared.status, 0, prepared.stderr);
  const ready = JSON.parse(prepared.stdout);
  assert.equal(ready.modelInvoked, false);
  assert.deepEqual(
    readInformalizationRequest(dir).sources.map(s => s.text),
    [LIB_SOURCE, PROOF_SOURCE],
  );
  const inspected = invoke('inspect');
  assert.equal(inspected.status, 0, inspected.stderr);
  const saved = JSON.parse(inspected.stdout);
  assert.deepEqual(saved.request, ready.request);
  assert.equal(saved.requestDigest, ready.requestDigest);
  assert.deepEqual(saved.artifact, { status: 'missing', valid: false });
  for (const id of ['claude-code', 'opencode', 'cli'] as const) {
    const peer = workflowHarnessFixture(temp, id);
    const dir = path.join(temp, 'prepared-' + id);
    const chosen = invoke('prepare', [...options, ...peer.flags], dir);
    assert.equal(chosen.status, 0, chosen.stderr);
    const result = readInformalizationRequest(dir).request;
    const bound = bindResearchHarness(
      id,
      peer.binding.executable,
      peer.binding.profile,
      process.env,
      result.writer.model,
    );
    assert.deepEqual(result.writer.agentHarness, bound);
    assert.ok(
      result.auditors.every(a => JSON.stringify(a.agentHarness) === JSON.stringify(result.writer.agentHarness)),
    );
  }
  fs.chmodSync(path.join(dir, 'sources/Lib.lean'), 0o600);
  fs.appendFileSync(path.join(dir, 'sources/Lib.lean'), '-- changed');
  const changed = invoke('inspect');
  assert.notEqual(changed.status, 0);
  assert.match(changed.stderr, /informalization_source_changed: Lib.lean/);
  console.log(
    'Native explanation prepare and inspect read two frozen modules without Bun and reject a changed dependency.',
  );
  if (process.argv.includes('--online')) {
    const peer = nativeRoleFixture(
      path.join(temp, 'peer'),
      `
def answer(data, params):
    assert params['outputSchema']
    reply = {'inputDigest':data['inputDigest'], 'sections':[]}
    final = data['batch']['final']
    if data['schema'].endswith('-write-input.v1'):
        if data['round'] > 1:
            assert 'auditor-1' in data['feedback']
            assert data['previousOutput']['sections']
        reply['overview'] = 'Addition by zero leaves a number unchanged.' if final else None
        reply['route'] = [
            {'claim':'Establish the equality for doubling.', 'declarations':['double_eq']},
            {'claim':'Use the fact that addition by zero leaves the input unchanged.', 'declarations':[data['target']]},
        ] if final else None
        for unit in data['units']:
            name, source = unit['declaration'], unit['source']
            statement = 'The equality for ' + name
            excerpt = next(s for s in ['rfl', 'omega', 'exact double_eq n', 'n + n'] if s in source)
            step = {'text':'Apply the recorded Lean step.', 'uses':unit['mustCite'], 'lean':[excerpt], 'links':[]}
            reply['sections'].append({'declaration':name, 'title':name, 'statement':statement,
                'proof':[step], 'statementLinks':[{'text':name, 'lean':name}],
                'summary':'An imprecise first draft.' if name == 'lib_fact' and data['round'] == 1
                    else 'The local declaration follows by the stated calculation.'})
    else:
        assert data['schema'].endswith('-audit-input.v1')
        assert 'problemStatement' not in data and 'feedback' not in data
        reply.update(summary='I compared the prose against the frozen Lean definitions and proofs.',
            overview={'verdict':'consistent' if final else 'absent', 'explanation':''},
            route={'verdict':'consistent' if final else 'absent', 'explanation':''})
        for section, goals in zip(data['explanation']['sections'], data['stepGoals']):
            reject = section['summary'] == 'An imprecise first draft.'
            reply['sections'].append({'declaration':section['declaration'],
                'statement':{'verdict':'faithful', 'explanation':''},
                'summary':{'verdict':'mismatch' if reject else 'faithful',
                    'explanation':'State the calculation being used.' if reject else ''},
                'steps':[{'verdict':'justified', 'explanation':'', 'goals':'unrecorded' if g is None else 'consistent'} for g in goals['steps']],
                'omissions':[]})
    return reply
`,
    );
    const online = path.join(temp, 'online');
    const native = (args: string[]) =>
      spawnSync(bin, ['__package', path.join(root, 'bin/math.ts'), ...args], {
        env: {
          ...process.env,
          PATH: [path.join(os.homedir(), '.elan/bin'), '/usr/bin', '/bin'].join(':'),
          DEEPSCIENTIST_MATH_ENV_FILE: path.join(temp, 'empty.math.env'),
          SUB2API_WESTLAKE_API_KEY: 'local-test-no-network',
        },
        encoding: 'utf8',
        timeout: 120_000,
      });
    const invokeOnline = (phase: string, args: string[] = []) =>
      native(['informalize', '--phase', phase, '--directory', online, ...args]);
    const build = native(['build', '--native-only', '--state-root', path.join(temp, 'native-build')]);
    assert.equal(build.status, 0, build.stderr || build.stdout);
    const nativeManifest = JSON.parse(build.stdout).buildManifestRef;
    const job = invokeOnline('prepare', [
      ...options.slice(0, -2),
      '--build-manifest',
      nativeManifest,
      '--codex',
      peer.executable,
      '--profile',
      peer.profile,
      '--max-units-per-batch',
      '2',
      '--max-run-seconds',
      '90',
      '--max-turn-seconds',
      '20',
      '--max-compile-seconds',
      '45',
    ]);
    assert.equal(job.status, 0, job.stderr || job.stdout);
    const completed = invokeOnline('run');
    const savedState = JSON.parse(fs.readFileSync(path.join(online, 'state.json'), 'utf8'));
    assert.equal(
      completed.status,
      0,
      (completed.stderr || completed.stdout) +
        JSON.stringify(savedState.batches.map((b: { feedback?: string }) => b.feedback)),
    );
    const report = JSON.parse(completed.stdout);
    assert.equal(report.status, 'approved');
    assert.equal(report.approvedBatches, 2);
    const artifact = path.join(online, 'artifact');
    const evidence = readInformalizationArtifact(artifact);
    assert.equal(evidence.outline.goalStates?.status, 'complete');
    assert.deepEqual(
      evidence.outline.units.map(u => u.name),
      ['lib_fact', 'double', 'double_eq', 'double_add_zero'],
    );
    assert.ok(evidence.outline.units.at(-1)?.goals?.tactics.some(t => t.tactic === 'exact double_eq n'));
    assert.deepEqual(
      evidence.batches.map(batch => batch.rounds),
      [2, 1],
    );
    assert.equal(new Set(evidence.sessions.map(s => s.threadId)).size, 9);
    assert.equal(report.tokenBudget.reportedTotalTokens, 36);
    const stateFile = path.join(online, 'state.json');
    const state = fs.readFileSync(stateFile, 'utf8');
    const resumed = invokeOnline('run');
    assert.equal(resumed.status, 0, resumed.stderr || resumed.stdout);
    assert.deepEqual(JSON.parse(resumed.stdout), report);
    assert.equal(fs.readFileSync(stateFile, 'utf8'), state);
    console.log(
      'Native explanation compiled Lean, audited two batches and reopened the verified archive without another turn.',
    );

    const installed = path.join(temp, 'installed');
    const installedBin = path.join(installed, 'bin', 'theorem-os');
    fs.mkdirSync(path.dirname(installedBin), { recursive: true });
    fs.copyFileSync(bin, installedBin);
    const install = (...args: string[]) => {
      const result = spawnSync(installedBin, args, {
        cwd: installed,
        env: {
          ...process.env,
          PATH: [path.join(os.homedir(), '.elan/bin'), '/usr/bin', '/bin'].join(':'),
          DEEPSCIENTIST_MATH_ENV_FILE: path.join(temp, 'empty.math.env'),
          SUB2API_WESTLAKE_API_KEY: 'local-test-no-network',
        },
        encoding: 'utf8',
        timeout: 120_000,
      });
      assert.equal(result.status, 0, result.stderr || result.stdout);
      return JSON.parse(result.stdout);
    };
    const stateRoot = path.join(temp, 'installed-state');
    const installedManifest = install('build', '--native-only', '--state-root', stateRoot).buildManifestRef;
    const singleProof = path.join(temp, 'Standalone.lean');
    fs.writeFileSync(
      singleProof,
      '-- <script>example & unsafe</script>\n' + PROOF_SOURCE.replace('import Lib\n', LIB_SOURCE),
    );
    const explanationDir = path.join(temp, 'standalone-explanation');
    install(
      'informalize',
      '--phase',
      'prepare',
      '--directory',
      explanationDir,
      '--proof-file',
      singleProof,
      '--target',
      'double_add_zero',
      '--environment',
      'standard',
      '--build-manifest',
      installedManifest,
      '--codex',
      peer.executable,
      '--profile',
      peer.profile,
      '--max-units-per-batch',
      '2',
    );
    install('informalize', '--phase', 'run', '--directory', explanationDir);
    const explanationHtml = path.join(temp, 'proof.html');
    const exportReport = (command: string, directory: string, output: string) => {
      const report = install(command, '--phase', 'report', '--directory', directory, '--output', output);
      assert.equal(report.modelInvoked, false);
      const html = fs.readFileSync(output, 'utf8');
      assert.equal(report.bytes, Buffer.byteLength(html));
      assert.doesNotMatch(html, /<script|\b(?:src|href)="(?!#)/i);
      assert.equal(fs.statSync(output).mode & 0o777, 0o400);
      return html;
    };
    const explanation = exportReport('informalize', explanationDir, explanationHtml);
    assert.match(explanation, /Lean proof/);
    assert.match(explanation, /&lt;script&gt;example &amp; unsafe&lt;\/script&gt;/);
    assert.match(explanation, /Addition by zero leaves a number unchanged/);
    assert.match(explanation, /href="#lean-\d+">double_add_zero/);
    const formalizationDir = path.join(temp, 'standalone-formalization');
    install('formalize', '--phase', 'replay', '--directory', formalizationDir, '--build-manifest', installedManifest);
    const formalization = exportReport('formalize', formalizationDir, path.join(temp, 'formalization.html'));
    assert.match(formalization, /Original statement/);
    assert.match(formalization, /Lean targets/);
    assert.match(formalization, /n \+ 0 = n/);
    console.log('Installed CLI exported self-contained Lean formalization and proof explanation reports.');
  }
} finally {
  for (const directory of [...roots, temp]) fs.rmSync(directory, { recursive: true, force: true });
}
