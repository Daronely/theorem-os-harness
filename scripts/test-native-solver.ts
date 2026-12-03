import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { bootstrapLocalExample } from '../src/math/localExample';
import { buildBwrapArguments } from '../src/math/verifier';
import { MATH_BUILD_INPUTS } from '../src/math/mathBuildManifest';
import { nativeProcess } from '../src/math/nativeProcess';
import { readSolverRunState } from '../src/solver/archive';
import { runSolver } from '../src/solver/run';
import { replayModules } from './mathematics/runExample';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');

function sandboxArguments(directory: string) {
  const options = {
    candidateRoot: directory,
    projectRelative: 'nested',
    toolchainRoot: '/opt/lean',
    toolchainBin: '/toolchains/elan/bin',
    runtimeRoot: '',
    lakePackagesPath: '',
    command: 'lake',
    commandArgs: ['env', 'lean', '--json', 'Goal.lean'],
    testCounter: '',
    testAxioms: '',
  };
  return [
    {},
    { projectRelative: '', toolchainRoot: '', toolchainBin: '' },
    { lakePackagesPath: '/frozen', lakePackagesMountPath: '/packages' },
    { lakePackagesPath: '/cache', writablePackageOverlay: true, runtimeRoot: '/trusted/node' },
    {
      lakePackagesPath: '/sealed',
      lakePackagesFd: 3,
      leanLauncherPath: '/launcher',
      lakePackageOverridesPath: '/overrides',
      lakeManifestPath: '/manifest',
    },
    { testCounter: '/workspace/test-count', testAxioms: 'fixture' },
  ].map(change => buildBwrapArguments({ ...options, ...change }));
}

async function replay(directory: string, manifest: string) {
  assert(nativeProcess, 'The solver must load the pinned Rust backend');
  assert.deepEqual(
    sandboxArguments(directory),
    JSON.parse(fs.readFileSync(path.join(directory, 'sandbox-argv.json'), 'utf8')),
  );
  const task = path.join(directory, 'task.md');
  fs.writeFileSync(task, 'Prove both original addition targets.');
  const cases = [
    { name: 'kernel', args: ['--check-statement'], code: 0, status: 'evaluated_passed', evaluator: 'passed' },
    {
      name: 'rejection',
      args: ['--evaluator-command', 'exit 1'],
      code: 2,
      status: 'evaluated_failed',
      evaluator: 'failed',
    },
    {
      name: 'unavailable',
      args: ['--evaluator-command', 'exit 127'],
      code: 1,
      status: 'runtime_error',
      evaluator: 'error',
      reason: 'math_evaluator_environment_unavailable',
    },
    {
      name: 'timeout',
      args: ['--evaluator-command', 'sleep 60', '--evaluator-timeout-seconds', '1'],
      code: 1,
      status: 'runtime_error',
      evaluator: 'error',
      reason: 'math_evaluation_timeout',
    },
  ];
  for (const test of cases) {
    const workspace = path.join(directory, test.name, 'workspace');
    const receipt = bootstrapLocalExample(workspace);
    const output = path.join(directory, test.name, 'result.json');
    const args = [
      '--workspace',
      workspace,
      '--task-file',
      task,
      '--build-manifest',
      manifest,
      '--output',
      output,
      '--workers',
      '1',
      '--no-explanations',
      '--max-turns',
      '2',
      ...test.args,
    ];
    const code = await runSolver(args, root, replayModules());
    const result = JSON.parse(fs.readFileSync(output, 'utf8'));
    assert.equal(code, test.code, JSON.stringify(result));
    assert.equal(result.status, test.status);
    assert.equal(result.evaluator.status, test.evaluator);
    assert.equal(result.reason, test.reason);
    assert.equal(result.solver_ready_receipt_valid, true);
    assert.equal(result.completion_signal_valid, code === 0);
    const state = readSolverRunState(result.stateFile);
    assert.equal(state.turns, 2);
    assert.equal(state.phase, 'finished');
    assert.equal(state.check?.commit, result.solution_commit);
    if (test.name === 'kernel') {
      assert.equal(result.evaluator.method, 'host-lean-kernel-all-targets');
      const checks = result.evaluator.verification.verification.results;
      assert.deepEqual(
        checks.map((item: { theoremName: string }) => item.theoremName).sort(),
        receipt.publicObligations.map(item => item.name).sort(),
      );
      const saved = fs.readFileSync(result.stateFile);
      assert.equal(await runSolver([...args, '--resume'], root, replayModules()), 0);
      assert.equal(await runSolver([...args, '--resume', '--effort=max'], root, replayModules()), 1);
      assert.deepEqual(fs.readFileSync(result.stateFile), saved);
      assert.deepEqual(JSON.parse(fs.readFileSync(output, 'utf8')), result);
    } else if (test.name !== 'timeout') {
      assert.equal(result.evaluator.method, 'external-command');
      assert.equal(result.evaluator.result.exitCode, test.name === 'rejection' ? 1 : 127);
    }
    console.log(`native solver ${test.name} passed (${result.status})`);
  }
}

if (process.argv[2] === '--replay') {
  await replay(process.argv[3], process.argv[4]);
} else {
  const addon = path.resolve(
    process.env.THEOREMOS_TEST_PROCESS_ADDON || path.join(root, 'target/release/libtheoremos_process.so'),
  );
  const digest = createHash('sha256').update(fs.readFileSync(addon)).digest('hex');
  const directory = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'native-solver-')));
  try {
    fs.writeFileSync(path.join(directory, 'sandbox-argv.json'), JSON.stringify(sandboxArguments(directory)));
    // The headless build writes out/main, so build and run inside a disposable checkout.
    const source = path.join(directory, 'source');
    fs.mkdirSync(source);
    const inputs = [...MATH_BUILD_INPUTS.map(file => file.split('/')[0]), 'src', 'resources', 'skills'];
    for (const relative of new Set(inputs))
      fs.cpSync(path.join(root, relative), path.join(source, relative), { recursive: true });
    fs.symlinkSync(path.join(root, 'node_modules'), path.join(source, 'node_modules'), 'dir');
    const build = execFileSync(
      process.execPath,
      ['scripts/build.ts', '--native-process', addon, '--state-root', directory],
      { cwd: source, encoding: 'utf8' },
    );
    execFileSync(
      process.execPath,
      [
        '--define',
        '__THEOREMOS_WORKER_PROCESS_SHA256__:' + JSON.stringify(digest),
        '--define',
        '__THEOREMOS_TEST_TACTIC_BATTERY_CACHE_ROOT__:' + JSON.stringify(path.join(directory, 'cache')),
        'scripts/test-native-solver.ts',
        '--replay',
        directory,
        JSON.parse(build).buildManifestRef,
      ],
      { cwd: source, stdio: 'inherit' },
    );
  } finally {
    fs.rmSync(directory, { recursive: true, force: true });
  }
}
