import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { promisify } from 'node:util';
import { execFile, spawnSync } from 'node:child_process';
import { createServer } from 'node:http';
import { pathToFileURL } from 'node:url';
import { workflowHarnessFixture } from '../tests/helpers/workflowHarnessFixture';
import { bindResearchHarness } from '../src/runtime/researchHarness';
import { buildFixture } from '../tests/helpers/formalizationFixture';
import { informalizationFixture, LIB_SOURCE, PROOF_SOURCE } from '../tests/helpers/informalizationFixture';
import { nativeRoleFixture } from '../tests/helpers/nativeRoleFixture';
import { readInformalizationArtifact, readInformalizationRequest } from '../src/math/informalization';

const answers = `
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
`;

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
    const peer = nativeRoleFixture(path.join(temp, 'peer'), answers);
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
    const inDirectory = (cwd: string, ...args: string[]) => {
      const result = spawnSync(installedBin, args, {
        cwd,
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
    const install = (...args: string[]) => inDirectory(installed, ...args);
    const stateRoot = path.join(temp, 'installed-state');
    const installedManifest = install('build', '--native-only', '--state-root', stateRoot).buildManifestRef;
    const singleProof = path.join(temp, 'Standalone.lean');
    const source =
      '/- 数学 🚀\n<script>example & unsafe</script> -/\n' + PROOF_SOURCE.replace('import Lib\n', LIB_SOURCE);
    fs.writeFileSync(singleProof, source);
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
    const exportReport = (command: string, directory: string, output: string, cwd = installed, interactive = false) => {
      const report = inDirectory(cwd, command, '--phase', 'report', '--directory', directory, '--output', output);
      assert.equal(report.modelInvoked, false);
      const html = fs.readFileSync(output, 'utf8');
      assert.equal(report.bytes, Buffer.byteLength(html));
      if (interactive) assert.match(html, /<template id="report-lean-rows">/u);
      else assert.doesNotMatch(html, /<script|\b(?:src|href)="(?!#)/i);
      assert.equal(fs.statSync(output).mode & 0o777, 0o400);
      return html;
    };
    const explanation = exportReport('informalize', explanationDir, explanationHtml);
    assert.match(explanation, /Lean proof/);
    assert.match(explanation, /&lt;script&gt;example &amp; unsafe&lt;\/script&gt;/);
    assert.match(explanation, /class="lean-tok-comment">\/- 数学 🚀<\/span>/u);
    assert.match(
      explanation,
      /class="lean-tok-comment">&lt;script&gt;example &amp; unsafe&lt;\/script&gt; -\/<\/span>/u,
    );
    assert.match(explanation, /Addition by zero leaves a number unchanged/);
    assert.match(explanation, /href="#lean-\d+">double_add_zero/);
    const formalizationDir = path.join(temp, 'standalone-formalization');
    install('formalize', '--phase', 'replay', '--directory', formalizationDir, '--build-manifest', installedManifest);
    const formalization = exportReport('formalize', formalizationDir, path.join(temp, 'formalization.html'));
    assert.match(formalization, /Original statement/);
    assert.match(formalization, /Lean targets/);
    assert.match(formalization, /n \+ 0 = n/);
    const checkout = path.join(temp, 'checkout-without-web-assets');
    fs.mkdirSync(path.join(checkout, 'scripts'), { recursive: true });
    fs.writeFileSync(path.join(checkout, 'extraction.json'), '{}');
    fs.writeFileSync(path.join(checkout, 'scripts/build.ts'), '');
    const checkoutExplanation = path.join(temp, 'checkout', 'proof.html');
    const checkoutFormalization = path.join(temp, 'checkout', 'formalization.html');
    fs.mkdirSync(path.dirname(checkoutExplanation));
    assert.equal(exportReport('informalize', explanationDir, checkoutExplanation, checkout), explanation);
    assert.equal(exportReport('formalize', formalizationDir, checkoutFormalization, checkout), formalization);
    console.log('Installed CLI and checkout without Web assets exported the same standalone Lean reports.');
    if (process.argv.includes('--browser')) {
      const { chromium } = await import('playwright');
      const interactiveHtml = path.join(temp, 'interactive-proof.html');
      exportReport('informalize', explanationDir, interactiveHtml, process.cwd(), true);
      const url = pathToFileURL(interactiveHtml).href;
      const browser = await chromium.launch({ headless: true });
      try {
        const page = await browser.newPage();
        const requests: string[] = [];
        const errors: string[] = [];
        page.on('request', request => requests.push(request.url()));
        page.on('pageerror', error => errors.push(error.message));
        await page.goto(url);
        await page.locator('#explain-content:not([hidden])').waitFor();
        const code = page.locator('#explain-lean-code');
        assert.deepEqual(await code.locator('.lean-text').allTextContents(), source.replace(/\n$/u, '').split('\n'));
        assert.deepEqual((await code.locator('.lean-tok-comment').allTextContents()).slice(0, 2), [
          '/- 数学 🚀',
          '<script>example & unsafe</script> -/',
        ]);
        assert.equal(await code.locator('script').count(), 0);
        assert.deepEqual(
          requests.filter(request => !/^(?:data|blob):/u.test(request)),
          [url],
        );
        assert.deepEqual(errors, []);
      } finally {
        await browser.close();
      }
      console.log(
        'The native interactive proof report opened offline with the original Lean text and highlighted comments.',
      );
    }
  }
  if (process.argv.includes('--generic')) {
    const generic = path.join(temp, 'generic-explanation');
    const installed = path.join(temp, 'generic-install', 'bin', 'theorem-os');
    fs.mkdirSync(path.dirname(installed), { recursive: true });
    fs.copyFileSync(bin, installed);
    const profile = path.join(temp, 'generic-profile');
    fs.mkdirSync(profile);
    const agent = path.join(temp, 'generic-agent.py');
    fs.writeFileSync(
      agent,
      `#!/usr/bin/python3
import json, os, pathlib, sys, urllib.error, urllib.request
${answers}

model, effort = sys.argv[1:]
assert 'PROOF_EXPLANATION_FIXTURE_KEY' not in os.environ
assert 'local-generic-fixture-credential' not in pathlib.Path('/profile/settings.json').read_text()
assert 'Read the frozen INPUT.json' in sys.stdin.read()
assert pathlib.Path('/profile/settings.json').read_text() == '/workspace'
gateway = os.environ['GENERIC_CLI_RELAY_URL'] + '/responses'

def request(model):
    body = json.dumps(dict(model=model, reasoning=dict(effort=effort), input='fixture')).encode()
    return urllib.request.Request(gateway, data=body, headers={
        'Content-Type': 'application/json',
        'Authorization': 'Bearer ' + os.environ['GENERIC_CLI_RELAY_KEY'],
    })
try:
    urllib.request.urlopen(request('wrong-model'), timeout=5)
    raise AssertionError('Model pin escaped the relay')
except urllib.error.HTTPError as err:
    assert err.code == 400

with urllib.request.urlopen(request(model), timeout=5) as response:
    assert json.load(response)['status'] == 'completed'
data = json.loads(pathlib.Path('INPUT.json').read_text())
reply = answer(data, {'outputSchema': True})
pathlib.Path('OUTPUT.tmp').write_text(json.dumps(reply))
pathlib.Path('OUTPUT.tmp').rename('OUTPUT.json')
`,
      { mode: 0o700 },
    );
    let served = 0;
    const server = createServer(async (req, response) => {
      try {
        assert.equal(req.url, '/v1/responses');
        assert.equal(req.headers.authorization, 'Bearer local-generic-fixture-credential');
        const chunks = [];
        for await (const chunk of req) chunks.push(chunk);
        const request = JSON.parse(Buffer.concat(chunks).toString());
        assert.equal(request.model, 'fixture');
        assert.equal(request.store, false);
        assert.deepEqual(request.reasoning, { effort: 'high' });
        served++;
        response.writeHead(200, { 'Content-Type': 'application/json' });
        response.end(
          JSON.stringify({
            id: 'resp-' + served,
            status: 'completed',
            usage: { input_tokens: 3, output_tokens: 1, total_tokens: 4 },
          }),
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
        path.join(profile, 'cli.json'),
        JSON.stringify({
          schema: 'theorem-os.cli-harness.v1',
          executable: agent,
          args: ['{model}', '{effort}'],
          efforts: ['high'],
          sealedRole: {
            runtime: { interpreter: '/usr/bin/python3' },
            provider: {
              wireApi: 'responses',
              baseUrl: `http://127.0.0.1:${address.port}/v1`,
              apiKeyEnvironment: 'PROOF_EXPLANATION_FIXTURE_KEY',
            },
            client: { baseUrlEnvironment: 'GENERIC_CLI_RELAY_URL', apiKeyEnvironment: 'GENERIC_CLI_RELAY_KEY' },
            profileFiles: { 'settings.json': '{workspace}' },
          },
        }),
      );
      const run = promisify(execFile);
      const invoke = async (...args: string[]) => {
        try {
          const { stdout } = await run(installed, args, {
            cwd: path.dirname(installed),
            env: {
              ...process.env,
              PATH: [path.join(os.homedir(), '.elan/bin'), '/usr/bin', '/bin'].join(':'),
              DEEPSCIENTIST_MATH_ENV_FILE: path.join(temp, 'empty.math.env'),
              PROOF_EXPLANATION_FIXTURE_KEY: 'local-generic-fixture-credential',
            },
            timeout: 120_000,
          });
          return JSON.parse(stdout);
        } catch (error) {
          const result = error as { stderr?: string; stdout?: string };
          throw new Error(`Native CLI explanation failed. ${result.stderr ?? ''} ${result.stdout ?? ''}`, {
            cause: error,
          });
        }
      };
      const manifest = (await invoke('build', '--native-only', '--state-root', path.join(temp, 'generic-state')))
        .buildManifestRef;
      const explain = (phase: string, ...args: string[]) =>
        invoke('informalize', '--phase', phase, '--directory', generic, ...args);
      await explain(
        'prepare',
        ...options.slice(0, -2),
        '--build-manifest',
        manifest,
        '--harness',
        'cli',
        '--harness-profile',
        profile,
        '--harness-executable',
        agent,
        '--model',
        'fixture',
        '--effort',
        'high',
        '--max-units-per-batch',
        '2',
        '--max-total-tokens',
        '40',
      );
      const report = await explain('run');
      assert.equal(report.status, 'approved');
      assert.equal(report.tokenBudget.reportedTotalTokens, 36);
      assert.equal(served, 9);
      const state = JSON.parse(fs.readFileSync(path.join(generic, 'state.json'), 'utf8'));
      assert.equal(state.sessions.length, 9);
      assert(
        state.sessions.every(
          (session: { requestUsageAccounting: { reportedRequests: number } }) =>
            session.requestUsageAccounting.reportedRequests === 1,
        ),
      );
      const evidence = readInformalizationArtifact(path.join(generic, 'artifact'));
      assert.deepEqual(
        evidence.batches.map(batch => batch.rounds),
        [2, 1],
      );
      assert.deepEqual(await explain('run'), report);
      assert.equal(served, 9);
      console.log(
        'The installed Rust CLI explained and audited a Lean proof using a generic Responses command, with provider usage and no repeat on resume.',
      );
    } finally {
      await new Promise<void>(resolve => server.close(() => resolve()));
    }
  }
} finally {
  for (const directory of [...roots, temp]) fs.rmSync(directory, { recursive: true, force: true });
}
