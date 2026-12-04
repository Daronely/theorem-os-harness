import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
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
  }
  console.log(
    'Rust replay published a module and checked a second proof with real Lean, without invoking Bun or Node.js. Native resume revalidated the pool.',
  );
} finally {
  fs.rmSync(temp, { recursive: true, force: true });
}
