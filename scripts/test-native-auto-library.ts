import assert from 'node:assert/strict';
import { execFile, spawnSync } from 'node:child_process';
import fs from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { autoBuildAdmission, autoBuildOperation } from '../src/solver/autoLibraryControl';
import { canonicalMathJson, mathDigest } from '../src/math/mathRuntimeIo';
import {
  autoLibraryModuleSummary,
  autoLibraryPlanJsonSchema,
  autoLibraryPlannerInput,
} from '../src/math/autoLibraryPlanner';
import { autoLibraryTheorems, reserveAutoLibraryName, takenAutoLibraryNames } from '../src/math/autoLibrary';
import { MATH_BUILD_INPUTS } from '../src/math/mathBuildManifest';
import { nativeRoleFixture } from '../tests/helpers/nativeRoleFixture';

const checkout = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const host = process.env.THEOREMOS_TEST_CLI ?? path.join(checkout, 'target/release/theorem-os');
const temp = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'theoremos-auto-replay-')));
const root = path.join(temp, 'source');
const fixture = path.join(temp, 'replay');
const build = path.join(fixture, 'build');
try {
  // Both Rust entry points freeze the same catalogue, previous feedback and input digest as old checkpoints.
  const addonPath = process.env.THEOREMOS_TEST_PROCESS_ADDON;
  const libraryHost = { exports: {} as { autoLibraryPlannerInput(data: string): unknown } };
  if (addonPath) process.dlopen(libraryHost, addonPath);
  const modules = [
    {
      file: 'Submission/Library/Test.lean',
      source: '/--First\u00a0 doc ☀-/' + '\nnamespace Hand\ndef value := 1\ntheorem prop : True := trivial\nend Hand',
    },
    {
      file: 'Submission/Library/Auto/Test.lean',
      source: 'namespace Auto.Deep\ntheorem α : True := trivial\nlemma β : True := α\nend Auto.Deep',
    },
  ];
  const metadata = {
    challengeId: 'old-checkpoint',
    challenge: 'theorem T : True := by sorry',
    task: 'Prove T.',
    environment: 'standard',
    taken: ['Other'],
    module: 1,
    round: 2,
    maxRounds: 4,
    feedback: 'retry\nλ',
    definitionTargets: ['f'],
    previous: { name: 'Old', summary: '', lean: '', target: null, application: null, remaining: null },
  };
  const library = modules.map(({ file, source }) => {
    const auto = file.startsWith('Submission/Library/Auto/'),
      names = autoLibraryTheorems(source);
    return {
      file,
      module: file.slice(0, -5).replaceAll('/', '.'),
      auto,
      declarations: names.length,
      theorems: auto ? names : [],
      summary: autoLibraryModuleSummary(source),
    };
  });
  const legacy = autoLibraryPlannerInput({ ...metadata, library });
  const checkPlanner = (data: unknown, expected: unknown) => {
    const raw = JSON.stringify(data);
    assert.deepEqual(autoBuildOperation(host, build, 'planner-input', raw), expected);
    if (addonPath) assert.deepEqual(libraryHost.exports.autoLibraryPlannerInput(raw), expected);
  };
  checkPlanner({ ...metadata, modules }, legacy);
  checkPlanner({ ...metadata, library }, legacy);
  checkPlanner({ ...metadata, modules: [{ ...modules[0], source: '/-!' + 'x'.repeat(599) + '📐.-/' }] }, null);
  // Exercise the packaged command in an isolated source root with no compiled TypeScript bundles.
  for (const name of new Set([...MATH_BUILD_INPUTS, 'src', 'scripts', 'bin', 'resources', 'skills'])) {
    fs.mkdirSync(path.dirname(path.join(root, name)), { recursive: true });
    fs.cpSync(path.join(checkout, name), path.join(root, name), { recursive: true });
  }
  const run = (phase: string, directory: string, offline = false, env: NodeJS.ProcessEnv = {}) =>
    spawnSync(
      host,
      ['__package', path.join(root, 'bin/math.ts'), 'auto-library', '--phase', phase, '--directory', directory],
      {
        cwd: root,
        encoding: 'utf8',
        maxBuffer: 4 << 20,
        env: { ...process.env, THEOREMOS_LIBRARY_HOST_CONFIG: undefined, ...(offline ? { PATH: '' } : {}), ...env },
      },
    );
  const blockedTools = path.join(temp, 'blocked-tools');
  const toolInvocation = path.join(temp, 'legacy-runtime-invoked');
  fs.mkdirSync(blockedTools);
  for (const tool of ['bun', 'node']) {
    fs.writeFileSync(
      path.join(blockedTools, tool),
      '#!/bin/sh\ntouch "$THEOREMOS_TEST_RUNTIME_INVOCATION"\nexit 81\n',
      {
        mode: 0o700,
      },
    );
  }
  const replay = run('replay', fixture, false, {
    PATH: blockedTools + path.delimiter + process.env.PATH,
    THEOREMOS_TEST_RUNTIME_INVOCATION: toolInvocation,
  });
  assert.equal(replay.status, 0, replay.stderr || replay.stdout);
  assert.equal(fs.existsSync(toolInvocation), false);
  const completed = JSON.parse(replay.stdout);
  assert.equal(completed.modelInvoked, false);
  assert.equal(completed.destination.status, 'evaluated_passed');
  assert.deepEqual(completed.outcomes, ['rejected,statement_failed,no_progress,published', 'none']);
  assert.deepEqual(
    JSON.parse(fs.readFileSync(path.join(checkout, 'rust/cli/src/auto_library/plan.schema.json'), 'utf8')),
    autoLibraryPlanJsonSchema(),
  );

  const buildState = JSON.parse(fs.readFileSync(path.join(build, 'state.json'), 'utf8'));
  for (const number of [3, 4]) {
    const saved = buildState.modules[0].rounds.find((item: { round: number }) => item.round === number);
    const output = path.join(build, 'modules/0', `round-${number}`, saved.prove, 'result.json');
    const archive = JSON.parse(fs.readFileSync(`${output}.runtime/state.json`, 'utf8'));
    const result = JSON.parse(fs.readFileSync(output, 'utf8'));
    assert.equal(archive.threadId, 'auto-library-preset-candidates');
    if (number === 4) {
      assert.equal(result.status, 'evaluated_passed');
      assert.equal(result.evaluator.method, 'host-lean-kernel-all-targets');
      assert.equal(result.evaluator.verification.commit, result.solution_commit);
    } else {
      assert.equal(archive.check.verification.status, 'failed');
      assert.equal(result.evaluator.status, 'skipped');
    }
  }
  const round = buildState.modules[0].rounds.find((item: { round: number }) => item.round === 2);
  const checkDirectory = path.join(build, 'modules/0/round-2', round.prove, 'result.json.runtime');
  const failedStatement = JSON.parse(fs.readFileSync(path.join(checkDirectory, 'statement-diagnostics.json'), 'utf8'));
  assert.equal(failedStatement.schema, 'theoremos.statement-check.v1');
  assert.equal(failedStatement.exitCode, 1);
  assert.match(JSON.stringify(failedStatement.messages), /doubel/);
  const downstream = path.join(fixture, 'destination/result.json.runtime');
  const downstreamResult = JSON.parse(fs.readFileSync(path.join(fixture, 'destination/result.json'), 'utf8'));
  assert.equal(downstreamResult.evaluator.method, 'host-lean-kernel-all-targets');
  assert.equal(downstreamResult.evaluator.verification.commit, downstreamResult.solution_commit);
  const packCheck = JSON.parse(fs.readFileSync(path.join(downstream, 'library-pack-diagnostics.json'), 'utf8'));
  assert.equal(packCheck.schema, 'theoremos.statement-check.v1');
  assert.equal(packCheck.exitCode, 0);
  assert.equal(
    packCheck.commit,
    JSON.parse(fs.readFileSync(path.join(downstream, 'state.json'), 'utf8')).problem.baseCommit,
  );
  assert(
    packCheck.phases.some(
      (phase: { file: string; exitCode: number }) =>
        phase.file === 'Submission/Library/Auto/Quadruple.lean' && phase.exitCode === 0,
    ),
  );
  const inspected = run('inspect', build, true);
  assert.equal(inspected.status, 0, inspected.stderr);
  const resumed = run('run', build, true);
  assert.equal(resumed.status, 0, resumed.stderr);
  assert.deepEqual(JSON.parse(resumed.stdout), JSON.parse(inspected.stdout));
  assert.deepEqual(JSON.parse(resumed.stdout).published, ['Quadruple']);

  const invalidProjection = path.join(temp, 'invalid.json');
  fs.writeFileSync(invalidProjection, 'false');
  assert.notEqual(run('run', build, true, { DEEPSCIENTIST_MATH_ENV_FILE: invalidProjection }).status, 0);

  const recordFile = path.join(fixture, 'pool/modules/Quadruple.json');
  const record = JSON.parse(fs.readFileSync(recordFile, 'utf8'));
  const request = JSON.parse(fs.readFileSync(path.join(build, 'request.json'), 'utf8'));
  const requestDigest = mathDigest(canonicalMathJson(request));
  const operation = (op: string, data: object) => autoBuildOperation(host, build, op, { requestDigest, ...data });
  const pool = path.join(fixture, 'pool');
  assert.equal(await reserveAutoLibraryName(pool, 'ClaimedByLegacy', 'second-build'), true);
  assert.equal(operation('reserve', { name: 'Claimedbylegacy' }), false);
  assert.equal(operation('reserve', { name: 'ClaimedByRust' }), true);
  assert.equal(operation('reserve', { name: 'ClaimedByRust' }), true);
  assert(takenAutoLibraryNames(pool, 'second-build').includes('ClaimedByRust'));
  assert.throws(
    () => operation('reserve', { name: 'Drifted', requestDigest: '0'.repeat(64) }),
    /resume_identity_changed/,
  );
  const stored = fs.readFileSync(recordFile);
  const publication = { module: 0, round: 4, recordDigest: mathDigest(canonicalMathJson(record)) };
  operation('publish', publication);
  assert.deepEqual(fs.readFileSync(recordFile), stored);
  assert.throws(() => operation('publish', { ...publication, recordDigest: '0'.repeat(64) }), /publication_changed/);
  const reservation = path.join(pool, 'reservations/Quadruple.json');
  fs.renameSync(reservation, path.join(temp, 'reservation'));
  fs.renameSync(recordFile, path.join(temp, 'record'));
  assert.throws(() => operation('publish', publication), /reservation_missing/);
  assert.equal(fs.existsSync(recordFile), false);
  fs.renameSync(path.join(temp, 'reservation'), reservation);
  fs.renameSync(path.join(temp, 'record'), recordFile);
  fs.chmodSync(recordFile, 0o600);
  fs.writeFileSync(recordFile, JSON.stringify({ ...record, summary: 'changed after publication' }));
  assert.throws(() => operation('publish', publication), /name_taken/);
  const changed = run('run', build, true);
  assert.equal(changed.status, 1);
  assert.match(changed.stderr, /auto_library_pool_changed/);

  // A missing receipt blocks admission only under a finite budget. A fractional second
  // can fund a new planner step but cannot fund a full second of prover time.
  const budget = {
    maxRunSeconds: 4,
    maxTotalTokens: 12,
    elapsedMs: 0,
    used: 0 as number | null,
    proverSeconds: 10,
    proverTokens: 5,
  };
  for (const delta of [
    {},
    { used: null },
    { used: 12 },
    { used: 13 },
    { used: 10 },
    { elapsedMs: 3999 },
    { elapsedMs: 4000, used: null },
    { maxRunSeconds: 0, maxTotalTokens: 0, proverSeconds: 0, proverTokens: 0, used: null },
  ]) {
    const input = { ...budget, ...delta };
    assert.deepEqual(autoBuildAdmission(input, build, host), autoBuildAdmission(input, build));
  }
  if (process.argv.includes('--online')) {
    const peer = nativeRoleFixture(
      path.join(temp, 'peer'),
      `
def answer(data, params):
    assert params.get('outputSchema') is None
    assert data['module'] == 0 and data['round'] == 1
    assert data['inputDigest'] in params['input'][0]['text']
    output = dict(inputDigest=data['inputDigest'], decision='none',
        reason='The frozen challenge needs no reusable dependency.', name=None,
        summary=None, sources=None, lean=None, target=None, application=None,
        remaining=None, consumerApplication=None)
    pathlib.Path('draft.json').write_text(json.dumps(output))
    pathlib.Path('draft.json').rename('OUTPUT.json')
    return None
`,
    );
    const online = path.join(temp, 'online');
    const challenge = path.join(temp, 'challenge.lean');
    const projection = path.join(temp, 'empty.math.env');
    fs.writeFileSync(challenge, 'theorem direct : True := by sorry\n');
    fs.writeFileSync(projection, '');
    const invoke = (phase: string, args: string[] = []) =>
      spawnSync(
        host,
        ['__package', path.join(root, 'bin/math.ts'), 'auto-library', '--phase', phase, '--directory', online, ...args],
        {
          cwd: root,
          encoding: 'utf8',
          timeout: 120_000,
          env: {
            ...process.env,
            THEOREMOS_LIBRARY_HOST_CONFIG: undefined,
            PATH: [blockedTools, path.join(os.homedir(), '.elan/bin'), '/usr/bin', '/bin'].join(path.delimiter),
            THEOREMOS_TEST_RUNTIME_INVOCATION: toolInvocation,
            DEEPSCIENTIST_MATH_ENV_FILE: projection,
            SUB2API_WESTLAKE_API_KEY: 'local-test-no-network',
          },
        },
      );
    const prepared = invoke('prepare', [
      '--challenge-id',
      'fixture/direct',
      '--challenge-file',
      challenge,
      '--environment',
      'standard',
      '--pool',
      path.join(temp, 'online-pool'),
      '--build-manifest',
      request.buildManifestRef,
      '--codex',
      peer.executable,
      '--profile',
      peer.profile,
    ]);
    assert.equal(prepared.status, 0, prepared.stderr);
    const first = invoke('run');
    assert.equal(first.status, 0, first.stderr || first.stdout);
    const summary = JSON.parse(first.stdout);
    assert.equal(summary.status, 'none');
    assert.equal(summary.plannerTokens, 4);
    assert.equal(summary.modelTurns, 1);
    const onlineState = JSON.parse(fs.readFileSync(path.join(online, 'state.json'), 'utf8'));
    const archived = JSON.parse(
      fs.readFileSync(path.join(online, onlineState.sessions[0].workspace, 'OUTPUT.json'), 'utf8'),
    );
    assert.equal(archived.decision, 'none');
    const resumed = invoke('run');
    assert.equal(resumed.status, 0, resumed.stderr);
    assert.deepEqual(JSON.parse(resumed.stdout), summary);
    assert.equal(fs.existsSync(toolInvocation), false);

    const team = path.join(temp, 'online-team');
    const moduleSource =
      'namespace TheoremOS.Auto.Identity\ntheorem reflexive (n : Nat) : n = n := by sorry\nend TheoremOS.Auto.Identity\n';
    const planner = path.join(temp, 'planner.py');
    const plannerProfile = path.join(temp, 'planner-profile');
    const credential = 'local-auto-fixture-credential';
    fs.mkdirSync(plannerProfile, { mode: 0o700 });
    fs.writeFileSync(
      planner,
      `#!/usr/bin/python3
import json, os, pathlib, sys, urllib.error, urllib.request
model, effort = sys.argv[1:]
assert 'AUTO_FIXTURE_KEY' not in os.environ
assert 'Choose one useful reusable dependency' in sys.stdin.read()
body = json.dumps(dict(model=model, reasoning=dict(effort=effort), input='fixture')).encode()
for i in range(2):
    request = urllib.request.Request(os.environ['AUTO_FIXTURE_URL'] + '/responses', data=body, headers={
        'Content-Type': 'application/json', 'Authorization': 'Bearer ' + os.environ['AUTO_FIXTURE_CAPABILITY']})
    try:
        with urllib.request.urlopen(request, timeout=10) as response:
            assert json.load(response)['status'] == 'completed'
    except urllib.error.HTTPError as rejected:
        assert i == 1 and 'math_total_token_limit' in rejected.read().decode()
data = json.loads(pathlib.Path('INPUT.json').read_text())
assert data['module'] == 0 and data['round'] == 1
output = dict(inputDigest=data['inputDigest'], decision='module', reason='An identity for the fixture.',
    name='Identity', summary='Reflexivity on natural numbers.', sources=[],
    lean=${JSON.stringify(moduleSource)}, target='direct',
    application='Apply TheoremOS.Auto.Identity.reflexive.', remaining=[], consumerApplication=None)
pathlib.Path('draft.json').write_text(json.dumps(output))
pathlib.Path('draft.json').rename('OUTPUT.json')
`,
      { mode: 0o700 },
    );
    const proof = path.join(temp, 'team-proof.lean');
    fs.writeFileSync(proof, moduleSource.replace('by sorry', 'by rfl'));
    const prover = path.join(temp, 'team-prover');
    fs.copyFileSync(path.join(checkout, 'tests/fixtures/native-team-peer.py'), prover);
    fs.chmodSync(prover, 0o700);
    const profile = path.join(temp, 'team-profile');
    fs.mkdirSync(profile, { mode: 0o700 });
    let plannerCalls = 0;
    const endpoint = http.createServer(async (request, response) => {
      if (request.url === '/v1/models') {
        response.writeHead(200).end();
        return;
      }
      try {
        assert.equal(request.url, '/v1/responses');
        assert.equal(request.headers.authorization, `Bearer ${credential}`);
        const chunks = [];
        for await (const chunk of request) chunks.push(chunk);
        const body = JSON.parse(Buffer.concat(chunks).toString());
        assert.equal(body.model, 'fixture-planner');
        assert.deepEqual(body.reasoning, { effort: 'high' });
        plannerCalls++;
        response.writeHead(200, { 'Content-Type': 'application/json' });
        response.end(
          JSON.stringify({ status: 'completed', usage: { input_tokens: 3, output_tokens: 1, total_tokens: 4 } }),
        );
      } catch (error) {
        response.writeHead(500).end(String(error));
      }
    });
    await new Promise<void>(resolve => endpoint.listen(0, '127.0.0.1', resolve));
    try {
      const address = endpoint.address();
      assert(address && typeof address === 'object');
      fs.writeFileSync(
        path.join(plannerProfile, 'cli.json'),
        JSON.stringify({
          schema: 'theorem-os.cli-harness.v1',
          executable: planner,
          efforts: ['high'],
          args: ['{model}', '{effort}'],
          sealedRole: {
            runtime: { interpreter: '/usr/bin/python3' },
            provider: {
              wireApi: 'responses',
              baseUrl: `http://127.0.0.1:${address.port}/v1`,
              apiKeyEnvironment: 'AUTO_FIXTURE_KEY',
            },
            client: { baseUrlEnvironment: 'AUTO_FIXTURE_URL', apiKeyEnvironment: 'AUTO_FIXTURE_CAPABILITY' },
          },
        }),
      );
      fs.writeFileSync(
        path.join(profile, 'config.toml'),
        `model_provider = "offline_fixture"\n[model_providers.offline_fixture]\nbase_url = "http://127.0.0.1:${address.port}/v1"\n`,
      );
      const runTeam = (phase: string, flags: string[] = [], directory = team) =>
        new Promise<{ status: string | number | undefined; stdout: string; stderr: string }>(resolve => {
          execFile(
            host,
            [
              '__package',
              path.join(root, 'bin/math.ts'),
              'auto-library',
              '--phase',
              phase,
              '--directory',
              directory,
              ...flags,
            ],
            {
              cwd: root,
              encoding: 'utf8',
              timeout: 150_000,
              env: {
                ...process.env,
                THEOREMOS_LIBRARY_HOST_CONFIG: undefined,
                PATH: [blockedTools, path.join(os.homedir(), '.elan/bin'), '/usr/bin', '/bin'].join(path.delimiter),
                THEOREMOS_TEST_RUNTIME_INVOCATION: toolInvocation,
                DEEPSCIENTIST_MATH_ENV_FILE: projection,
                FIXTURE_TEAM_PROOF: proof,
                AUTO_FIXTURE_KEY: credential,
                SUB2API_WESTLAKE_API_KEY: 'local-test-no-network',
              },
            },
            (error, stdout, stderr) => resolve({ status: error ? error.code : 0, stdout, stderr }),
          );
        });
      const teamFlags = [
        '--challenge-id',
        'fixture/team',
        '--challenge-file',
        challenge,
        '--environment',
        'standard',
        '--build-manifest',
        request.buildManifestRef,
        '--harness',
        'cli',
        '--harness-profile',
        plannerProfile,
        '--model',
        'fixture-planner',
        '--prover-model',
        'deepseek-flash',
        '--prover-harness',
        'codex',
        '--prover-harness-executable',
        prover,
        '--prover-harness-profile',
        profile,
        '--prover-max-turns',
        '2',
        '--max-rounds',
        '1',
      ];
      const proofFlags = [...teamFlags, '--pool', path.join(temp, 'team-pool')];
      const unsupported = await runTeam('prepare', [...proofFlags, '--prover-agent-team', '9']);
      assert.notEqual(unsupported.status, 0);
      assert.match(unsupported.stderr, /--prover-agent-team must be between 2 and 8/);
      const prepared = await runTeam('prepare', [...proofFlags, '--prover-agent-team', '2']);
      assert.equal(prepared.status, 0, prepared.stderr);
      const savedRequest = JSON.parse(fs.readFileSync(path.join(team, 'request.json'), 'utf8'));
      assert.equal(savedRequest.prover.agentTeam, 2);
      const first = await runTeam('run');
      assert.equal(first.status, 0, first.stderr || first.stdout);
      const summary = JSON.parse(first.stdout);
      assert.equal(summary.status, 'built', JSON.stringify(summary));
      assert.equal(summary.plannerTokens, 8);
      assert.deepEqual(summary.published, ['Identity']);
      const state = JSON.parse(fs.readFileSync(path.join(team, 'state.json'), 'utf8'));
      const caseRoot = path.join(team, 'modules/0/round-1');
      const round = state.modules[0].rounds[0];
      const child = JSON.parse(
        fs.readFileSync(path.join(caseRoot, round.prove, 'result.json.runtime/state.json'), 'utf8'),
      );
      assert.equal(child.researchDelegation.maxAgents, 2);
      assert.equal(child.agentTeam.workers.length, 1);
      assert.equal(child.agentTeam.workers[0].tasks[0].status, 'completed');
      const verification = JSON.parse(
        fs.readFileSync(path.join(caseRoot, round.verify, 'result.json.runtime/library-pack-diagnostics.json'), 'utf8'),
      );
      assert.equal(verification.exitCode, 0);
      const resumed = await runTeam('run');
      assert.equal(resumed.status, 0, resumed.stderr);
      assert.deepEqual(JSON.parse(resumed.stdout), summary);
      assert.equal(plannerCalls, 2);

      const exhausted = path.join(temp, 'online-planner-budget');
      const budget = await runTeam(
        'prepare',
        [...teamFlags, '--pool', path.join(temp, 'exhausted-pool'), '--max-total-tokens', '4'],
        exhausted,
      );
      assert.equal(budget.status, 0, budget.stderr);
      const stopped = await runTeam('run', [], exhausted);
      assert.equal(stopped.status, 2, stopped.stderr || stopped.stdout);
      const stoppedSummary = JSON.parse(stopped.stdout);
      assert.equal(stoppedSummary.status, 'exhausted');
      assert.equal(stoppedSummary.plannerTokens, 4);
      assert.equal(stoppedSummary.error, 'auto_library_token_limit');
      assert.equal(plannerCalls, 3);
      assert.equal(fs.existsSync(toolInvocation), false);
    } finally {
      await new Promise<void>(resolve => endpoint.close(() => resolve()));
    }
  }
  console.log(
    'Rust replay published a module and checked a second proof with real Lean, without invoking Bun or Node.js. Native resume revalidated the pool.',
  );
} finally {
  fs.rmSync(temp, { recursive: true, force: true });
}
