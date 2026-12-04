import assert from 'node:assert/strict';
import { execFile, spawn } from 'node:child_process';
import { once } from 'node:events';
import fs from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { promisify } from 'node:util';
import { setTimeout as delay } from 'node:timers/promises';
import { bootstrapLocalExample, LOCAL_EXAMPLE_PROOF } from '../src/math/localExample';
import { readSolverRunState } from '../src/solver/archive';

const exec = promisify(execFile);
const root = path.dirname(path.dirname(fileURLToPath(import.meta.url)));
const sourceBinary = path.resolve(process.env.THEOREMOS_TEST_CLI ?? path.join(root, 'target/release/theorem-os'));
const installed = process.argv.includes('--installed');
const sub2api = process.argv.includes('--sub2api');
const fullMathlib = process.argv.includes('--full-mathlib');
const compiledMathlib = process.argv.includes('--compiled-mathlib');
const sealedMathlib = fullMathlib || compiledMathlib;
const mathlib = sealedMathlib || process.argv.includes('--mathlib');
const definition = process.argv.includes('--definition');
const approval = process.argv.includes('--approval');
const handoff = process.argv.includes('--handoff')
  ? 'valid'
  : process.argv.includes('--handoff-wrong-type')
    ? 'wrong-type'
    : '';
const statement = sealedMathlib || process.argv.includes('--check-statement');
const testTeamPreflight = installed && !sub2api && !mathlib && !definition && !approval && !handoff;
const mathlibPackages = process.env.THEOREMOS_TEST_LEAN436_PACKAGES;
if (mathlib) assert(mathlibPackages, 'Set THEOREMOS_TEST_LEAN436_PACKAGES to a built Lean 4.36 package tree');
assert(!definition || (!mathlib && !sub2api), 'Use --definition as a separate fixture');
assert(!approval || (!mathlib && !sub2api && !definition), 'Use --approval as a separate fixture');
assert(!handoff || (!mathlib && !sub2api && !definition && !approval), 'Use the handoff as a separate fixture');
if (sub2api) {
  const parent = process.env.THEOREMOS_TEST_PARENT_NET_NS;
  assert(parent && fs.readlinkSync('/proc/self/ns/net') !== parent, 'Run Sub2API in an isolated network namespace');
}
const directory = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'native-team-cli-')));
const install = path.join(directory, 'bin');
const binary = installed ? path.join(install, 'theorem-os') : sourceBinary;
const cwd = installed ? directory : root;
let requests = 0;
const endpoint = http.createServer((request, response) => {
  if (sub2api && request.method === 'POST' && request.url === '/v1/responses') {
    assert.equal(request.headers.authorization, 'Bearer fixture-host-credential');
    request.resume();
    request.on('end', () => {
      response.writeHead(200, { 'Content-Type': 'text/event-stream' });
      response.end(
        'data: ' +
          JSON.stringify({
            type: 'response.completed',
            response: { id: 'fixture-' + ++requests, usage: { input_tokens: 5, output_tokens: 3, total_tokens: 8 } },
          }) +
          '\n\n',
      );
    });
    return;
  }
  response.writeHead(request.method === 'HEAD' && request.url === '/v1/models' ? 200 : 404);
  response.end();
});
try {
  await new Promise<void>(resolve => endpoint.listen(sub2api ? 8080 : 0, '127.0.0.1', resolve));
  const address = endpoint.address();
  assert(address && typeof address === 'object');
  const profile = path.join(directory, 'profile');
  const home = path.join(directory, 'home');
  fs.mkdirSync(profile);
  fs.mkdirSync(home);
  if (installed) {
    fs.mkdirSync(install);
    fs.copyFileSync(sourceBinary, binary);
    fs.chmodSync(binary, 0o700);
  }
  fs.writeFileSync(
    path.join(profile, 'config.toml'),
    sub2api
      ? `model_provider = "sub2api"
model = "deepseek-flash"
model_catalog_json = "models.json"
[model_providers.sub2api]
name = "Offline Sub2API"
base_url = "http://127.0.0.1:8080/v1"
wire_api = "responses"
env_key = "SUB2API_WESTLAKE_API_KEY"
`
      : `model_provider = "offline_fixture"\n[model_providers.offline_fixture]\nbase_url = "http://127.0.0.1:${address.port}/v1"\n`,
  );
  if (sub2api) fs.writeFileSync(path.join(profile, 'models.json'), '{"models":[{"slug":"deepseek-flash"}]}');
  const work = path.join(directory, 'work');
  const proof = path.join(directory, 'proof.lean');
  const task = path.join(directory, 'task.md');
  fs.writeFileSync(
    task,
    definition ? 'Construct the function and prove its specification.' : 'Prove the addition identities.',
  );
  const peer = path.join(directory, 'team-peer');
  fs.copyFileSync(path.join(root, 'tests/fixtures/native-team-peer.py'), peer);
  fs.chmodSync(peer, 0o700);
  const env = {
    PATH: '/usr/bin:/bin',
    HOME: home,
    ELAN_HOME: process.env.ELAN_HOME || path.join(os.homedir(), '.elan'),
    CODEX_HOME: profile,
    XDG_STATE_HOME: path.join(directory, 'state'),
    DEEPSCIENTIST_MATH_ENV_FILE: path.join(directory, 'no.env'),
    TMPDIR: directory,
    FIXTURE_TEAM_PROOF: proof,
    ...(approval && { FIXTURE_TEAM_APPROVAL: '1' }),
    ...(handoff && { FIXTURE_TEAM_HANDOFF: handoff }),
    ...(mathlib && {
      DEEPSCIENTIST_MATH_TRUSTED_CACHE_ROOTS: fs.realpathSync(mathlibPackages!),
    }),
    ...((mathlib || definition) && {
      FIXTURE_TEAM_LEAN_CHECK: '1',
    }),
    ...(sealedMathlib && { FIXTURE_TEAM_LEAN_CHECK_SECONDS: '90' }),
    ...(sub2api && { SUB2API_WESTLAKE_API_KEY: 'fixture-host-credential', FIXTURE_TEAM_SUB2API: '1' }),
  };
  if (mathlib) {
    const source = path.join(directory, 'draft.lean');
    const leaf = 'import Mathlib.Tactic.Linter.DirectoryDependency\n';
    const goal = fullMathlib
      ? 'import Mathlib\ntheorem pinnedNat : ({37} : Finset Nat).card = 1 := by\n'
      : leaf +
        (compiledMathlib
          ? 'theorem pinnedNat : 0 < Nat.succ 37 := by\n'
          : 'theorem pinnedNat (z : Int) (h : 0 ≤ z) : ∃ n : Nat, (n : Int) = z := by\n');
    fs.writeFileSync(source, goal + '  sorry\n');
    fs.writeFileSync(
      proof,
      fullMathlib
        ? goal + '  exact Finset.card_singleton 37\n'
        : compiledMathlib
          ? goal.replace(leaf, leaf + 'import Mathlib.Data.Nat.Init\n') + "  exact Nat.succ_pos'\n"
          : goal.replace(leaf, leaf + 'import Mathlib.Tactic.Lift\n') +
            '  lift z to Nat using h with n hn\n  exact ⟨n, rfl⟩\n',
    );
    await exec(
      binary,
      ['bootstrap-lean-task', '--environment', 'mathlib', '--source', source, '--task-file', task, '--workspace', work],
      { env, cwd },
    );
  } else if (definition) {
    const source = path.join(directory, 'draft.lean');
    const draft =
      'namespace Fixture\ndef chosen (n : Nat) : Nat := by sorry\n' +
      'theorem specification (n : Nat) : chosen n = n + 1 := by sorry\nend Fixture\n';
    fs.writeFileSync(source, draft);
    fs.writeFileSync(proof, draft.replace('by sorry', 'n + 1').replace('by sorry', 'by rfl'));
    const { stdout } = await exec(
      binary,
      [
        'bootstrap-lean-task',
        '--source',
        source,
        '--task-file',
        task,
        '--workspace',
        work,
        '--definition-targets',
        'Fixture.chosen',
      ],
      { env, cwd },
    );
    const receipt = JSON.parse(stdout);
    assert.deepEqual(
      receipt.publicObligations.map(({ name }: { name: string }) => name),
      ['Fixture.chosen', 'Fixture.specification'],
    );
  } else {
    bootstrapLocalExample(work);
    fs.writeFileSync(
      proof,
      handoff === 'valid' ? LOCAL_EXAMPLE_PROOF.replace('exact Nat.zero_add n', 'exact helper n') : LOCAL_EXAMPLE_PROOF,
    );
  }
  const buildOptions = installed ? [] : ['--root', root, '--state-root', directory];
  const { stdout } = await exec(binary, ['build', '--native-only', ...buildOptions], { env, cwd });
  const manifest = JSON.parse(stdout).buildManifestRef;
  if (installed) {
    assert.equal(path.dirname(path.dirname(path.dirname(manifest))), path.join(env.XDG_STATE_HOME, 'theorem-os'));
    assert.equal(JSON.parse(fs.readFileSync(manifest, 'utf8')).sourceRoot, install);
    const replayDir = path.join(directory, 'example');
    await exec(binary, ['example', 'replay', '--dir', replayDir], { env, cwd, timeout: 90_000 });
    const summary = JSON.parse(fs.readFileSync(path.join(replayDir, 'summary.json'), 'utf8'));
    assert.equal(summary.status, 'evaluated_passed');
    assert.equal(summary.modelInvoked, false);
  }
  const output = path.join(directory, 'result.json');
  const args = [
    'run',
    '--agent-team',
    '2',
    '--workspace',
    work,
    '--output',
    output,
    '--task-file',
    task,
    '--build-manifest',
    manifest,
    '--codex',
    peer,
    '--no-explanations',
    '--max-turns',
    approval ? '3' : '2',
    '--max-run-seconds',
    sealedMathlib ? '900' : mathlib ? '240' : '70',
    '--max-turn-seconds',
    sealedMathlib ? '120' : '50',
    ...(compiledMathlib ? ['--compiled-mathlib'] : []),
    ...(sealedMathlib && process.env.THEOREMOS_TEST_MATHLIB_IMAGE_CACHE
      ? ['--proof-environment-cache-dir', process.env.THEOREMOS_TEST_MATHLIB_IMAGE_CACHE]
      : []),
    ...(statement ? ['--check-statement'] : []),
    ...(approval ? ['--plan-approval'] : []),
  ];
  const solve = async (resume = false) => {
    try {
      await exec(binary, resume ? [...args, '--resume'] : args, {
        cwd,
        env,
        // Mathlib preparation is outside the run budget. Source-based
        // verification also recompiles imports for both Lean checks.
        timeout: sealedMathlib ? 1_500_000 : mathlib ? 300_000 : 90_000,
      });
    } catch (error) {
      if (fs.existsSync(output)) console.error(fs.readFileSync(output, 'utf8'));
      const checkLog = path.join(output + '.runtime', 'worktree/.scratch/team-lean-check.log');
      if (fs.existsSync(checkLog)) console.error(fs.readFileSync(checkLog, 'utf8'));
      throw error;
    }
    return JSON.parse(fs.readFileSync(output, 'utf8'));
  };
  if (testTeamPreflight) {
    const preflight = [...args, '--startup-only'];
    await exec(binary, preflight, { env, cwd, timeout: 90_000 });
    const result = JSON.parse(fs.readFileSync(output, 'utf8'));
    const state = readSolverRunState(result.stateFile);
    assert.equal(result.status, 'prepared');
    assert.equal(state.turns, 0);
    assert.equal(state.threadId, undefined);
    assert.equal(state.agentTeam?.transport, 'native-agent-control');
    assert.equal(state.researchDelegation?.maxAgents, 2);

    const runTutorial = (action: string, dir: string, ...flags: string[]) =>
      exec(binary, ['example', action, '--dir', dir, ...flags], { env, cwd, timeout: 90_000 });
    const prepareTutorial = (dir: string) =>
      runTutorial('prepare', dir, '--agent-team', '2', '--codex', peer, '--max-turns', '2');
    const preparedTutorial = path.join(directory, 'team-after-check');
    await prepareTutorial(preparedTutorial);
    const config = JSON.parse(fs.readFileSync(path.join(preparedTutorial, 'case.json'), 'utf8'));
    assert.equal(config.agentTeam, 2);
    await runTutorial('check', preparedTutorial);
    const summary = () => JSON.parse(fs.readFileSync(path.join(preparedTutorial, 'summary.json'), 'utf8'));
    assert.equal(summary().status, 'prepared');
    assert.equal(summary().modelInvoked, false);
    await runTutorial('resume', preparedTutorial);
    assert.equal(summary().status, 'evaluated_passed');
    assert.equal(summary().modelInvoked, true);
    await runTutorial('resume', preparedTutorial);
    assert.equal(summary().status, 'evaluated_passed');
    assert.equal(summary().modelInvoked, false);

    const newTutorial = path.join(directory, 'team-fresh-solve');
    await prepareTutorial(newTutorial);
    await runTutorial('solve', newTutorial);
    const solved = JSON.parse(fs.readFileSync(path.join(newTutorial, 'result.json'), 'utf8'));
    assert.equal(solved.status, 'evaluated_passed');
    assert.equal(solved.evaluator.method, 'host-lean-kernel-all-targets');
    assert.equal(readSolverRunState(solved.stateFile).agentTeam?.workers.length, 1);
  }
  let approvedVersion: string | undefined;
  if (approval) {
    const published = path.join(output + '.runtime', 'state.json');
    const child = spawn(binary, args, { cwd, env, stdio: 'ignore' });
    const exited = once(child, 'exit');
    try {
      const until = Date.now() + 20_000;
      while (!approvedVersion && child.exitCode === null && Date.now() < until) {
        let pending: ReturnType<typeof readSolverRunState> | undefined;
        try {
          if (fs.existsSync(published)) pending = readSolverRunState(published);
        } catch (error) {
          // The writer can replace state.json between the reader's identity checks.
          if (!(error instanceof Error && error.message === 'math_runtime_integrity')) throw error;
        }
        if (pending) {
          approvedVersion = pending.cooperation?.planVersion;
          if (approvedVersion) {
            assert.equal(pending.agentTeam!.workers.length, 0);
            assert.equal(pending.turns, 1);
            assert.equal(pending.check, undefined);
            assert.deepEqual(
              pending.cooperation!.tasks.map(row => row.task.id),
              ['goal_1', 'goal_2', 'research_1'],
            );
          }
        }
        if (!approvedVersion) await delay(30);
      }
      assert(approvedVersion, 'Lead did not publish the plan');
    } finally {
      child.kill('SIGTERM');
    }
    assert.deepEqual(await exited, [4, null]);
    const edit = (version: string) => exec(binary, ['edit', '--run', output, '--approve-plan', version], { cwd, env });
    await assert.rejects(edit('stale-version'), /math_plan_approval_version_conflict/);
    assert.equal(JSON.parse((await edit(approvedVersion)).stdout).status, 'queued');
  }
  const result = await solve(approval || testTeamPreflight);
  const state = readSolverRunState(result.stateFile);
  if (statement) {
    const report = JSON.parse(fs.readFileSync(path.join(output + '.runtime', 'statement-diagnostics.json'), 'utf8'));
    assert.equal(report.exitCode, 0);
    if (mathlib) {
      assert.match(report.packageSourceDigest, /^[a-f0-9]{64}$/);
      const checkDigest = result.evaluator.verification.packageSourceDigest;
      if (sealedMathlib) assert.equal(report.packageSourceDigest, checkDigest);
      else assert.notEqual(report.packageSourceDigest, checkDigest);
    }
  }
  assert.equal(result.status, 'evaluated_passed');
  assert.equal(state.turns, approval ? 3 : 2);
  assert.equal(state.agentTeam!.workers.length, 1);
  assert.equal(state.agentTeam!.workers[0]!.tasks[0]!.status, handoff === 'wrong-type' ? 'failed' : 'completed');
  const discussions = state.agentTeam!.nativeControl!.mailbox.filter(mail => mail.sentAt);
  assert.deepEqual(
    discussions.slice(0, 2).map(mail => [mail.author, mail.recipient, mail.message?.text]),
    [
      ['/root', '/root/analyst', 'Did you receive the assignment?'],
      ['/root/analyst', '/root', 'I received the assignment.'],
    ],
  );
  assert.equal(discussions.length, handoff ? 3 : 2);
  assert.deepEqual(
    discussions.map(mail => mail.status),
    handoff ? ['uncertain', 'accepted', 'accepted'] : ['accepted', 'accepted'],
  );
  assert.equal(result.evaluator.verification.commit, state.check!.commit);
  assert.notEqual(result.evaluator.verification.verification.sessionId, state.check!.verification!.sessionId);
  if (approval) {
    assert.equal(state.cooperation!.planApproval!.approvedVersion, approvedVersion);
    assert.deepEqual(await solve(true), result);
    console.log(
      'The installed Rust team stopped at route approval, rejected a stale version, and resumed through final Lean acceptance.',
    );
  } else if (handoff) {
    const team = state.agentTeam!;
    if (handoff === 'valid') {
      assert.equal(team.deliveries.length, 1);
      const delivery = JSON.parse(fs.readFileSync(team.deliveries[0]!.path, 'utf8'));
      assert.equal(delivery.verification.status, 'kernel_verified');
      assert.deepEqual(
        delivery.verification.results.map((row: { name: string }) => row.name),
        ['Tutorial.helper'],
      );
      assert.equal(team.adoptions.length, 1);
      assert.equal(team.adoptions[0]!.status, 'completed');
      assert.equal(team.adoptions[0]!.deliveryId, team.deliveries[0]!.id);
      assert.equal(team.adoptions[0]!.commit, result.evaluator.verification.commit);
    } else {
      assert.deepEqual(team.deliveries, []);
      assert.deepEqual(team.adoptions, []);
      assert.match(team.workers[0]!.tasks[0]!.error ?? '', /kernel type differs/);
    }
    const saved = fs.readFileSync(result.stateFile);
    assert.deepEqual(await solve(true), result);
    assert.deepEqual(fs.readFileSync(result.stateFile), saved);
    console.log(
      handoff === 'valid'
        ? 'The stopped worker delivered a checked helper, which the Lead adopted before final Lean acceptance. Resume kept the same adoption.'
        : 'The host refused a helper with the wrong nominated type and completed the proof without that delivery.',
    );
  } else if (definition) {
    assert.deepEqual(
      result.evaluator.verification.verification.results.map(({ theoremName }: { theoremName: string }) => theoremName),
      ['Fixture.chosen', 'Fixture.specification'],
    );
    assert.deepEqual(await solve(true), result);
    console.log(
      'The installed Rust CLI prepared a definition target, replayed it with its specification, and resumed the same result.',
    );
  } else if (mathlib) {
    const checked = result.evaluator.verification;
    assert.match(checked.packageSourceDigest, /^[a-f0-9]{64}$/);
    assert.equal(checked.packageSourceDigest, (state.check as { packageSourceDigest?: string }).packageSourceDigest);
    assert.deepEqual(await solve(true), result);
    console.log(
      sealedMathlib
        ? 'Rust-only team passed independent kernel replay against the sealed Mathlib image and resumed the same result.'
        : 'Rust-only team checked a new Mathlib import in its worker, replayed its pinned sources independently, and resumed the same result.',
    );
  } else {
    const saved = fs.readFileSync(result.stateFile);
    assert.deepEqual(await solve(true), result);
    assert.deepEqual(fs.readFileSync(result.stateFile), saved);
    const interruptedWorkspace = path.join(directory, 'interrupted');
    bootstrapLocalExample(interruptedWorkspace);
    const stoppedOutput = path.join(directory, 'stopped.json');
    const ready = path.join(stoppedOutput + '.runtime', 'worktree/.scratch/team-interrupt-ready');
    const stoppedArgs = args.map(arg => (arg === work ? interruptedWorkspace : arg === output ? stoppedOutput : arg));
    stoppedArgs[stoppedArgs.indexOf('--max-turns') + 1] = '3';
    const stoppedEnv = { ...env, FIXTURE_TEAM_INTERRUPT: ready };
    const child = spawn(binary, stoppedArgs, { cwd, env: stoppedEnv, stdio: 'ignore' });
    const exited = once(child, 'exit');
    try {
      const until = Date.now() + 20_000;
      while (!fs.existsSync(ready) && child.exitCode === null && Date.now() < until) await delay(30);
      assert(
        fs.existsSync(ready),
        fs.existsSync(stoppedOutput) ? fs.readFileSync(stoppedOutput, 'utf8') : 'Team did not exchange messages',
      );
    } finally {
      child.kill('SIGTERM');
    }
    assert.deepEqual(await exited, [4, null]);
    const stopped = JSON.parse(fs.readFileSync(stoppedOutput, 'utf8'));
    assert.equal(stopped.status, 'limit_reached');
    const stoppedState = readSolverRunState(stopped.stateFile);
    assert.equal(stoppedState.turns, 2);
    await exec(binary, [...stoppedArgs, '--resume'], { cwd, env: stoppedEnv, timeout: 90_000 });
    const resumed = JSON.parse(fs.readFileSync(stoppedOutput, 'utf8'));
    assert.equal(resumed.status, 'evaluated_passed');
    const resumedState = readSolverRunState(resumed.stateFile);
    assert.equal(resumedState.turns, 3);
    assert.equal(resumedState.threadId, stoppedState.threadId);
    assert.equal(
      resumedState.agentTeam!.workers[0]!.native!.threadId,
      stoppedState.agentTeam!.workers[0]!.native!.threadId,
    );
    assert.equal(resumedState.agentTeam!.nativeControl!.mailbox.filter(mail => mail.sentAt).length, 2);
    if (sub2api) {
      const usage = (state as { requestUsageAccounting?: { reportedRequests: number } }).requestUsageAccounting;
      assert.equal(usage?.reportedRequests, 2);
      assert.equal(requests, 5);
      assert.equal(
        fs.readFileSync(path.join(profile, 'models.json'), 'utf8'),
        '{"models":[{"slug":"deepseek-flash"}]}',
      );
    }
    console.log(
      'Rust-only team exchanged and replayed messages, stopped, restored its Lead and member, and passed independent Lean acceptance.',
    );
  }
} finally {
  endpoint.close();
  if (!process.env.THEOREMOS_KEEP_TEAM_FIXTURE) fs.rmSync(directory, { recursive: true, force: true });
  else console.error(directory);
}
