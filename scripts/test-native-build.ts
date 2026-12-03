import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { getLeanTaskEnvironment } from '../src/math/leanTaskEnvironment';
import { MATH_BUILD_INPUTS, MATH_RUNTIME_BUNDLES, readMathBuildManifest } from '../src/math/mathBuildManifest';

const checkout = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const binary = process.env.THEOREMOS_TEST_CLI ?? path.join(checkout, 'target/release/theorem-os');
const addon = path.resolve(
  process.env.THEOREMOS_TEST_PROCESS_ADDON || path.join(checkout, 'target/release/libtheoremos_process.so'),
);
const directory = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'theoremos-native-build-')));
const root = path.join(directory, 'source');
const output = path.join(root, 'out/main');
const options = ['--state-root', path.join(directory, 'state'), '--native-process', addon];
const build = () =>
  spawnSync(binary, ['build', ...options], {
    cwd: root,
    encoding: 'utf8',
    env: { ...process.env, PATH: '' },
  });
try {
  for (const name of new Set([...MATH_BUILD_INPUTS, 'src', 'scripts', 'bin', 'resources', 'skills'])) {
    fs.mkdirSync(path.dirname(path.join(root, name)), { recursive: true });
    fs.cpSync(path.join(checkout, name), path.join(root, name), { recursive: true });
  }
  fs.symlinkSync(path.join(checkout, 'node_modules'), path.join(root, 'node_modules'), 'dir');

  const legacy = spawnSync(process.execPath, ['scripts/build.ts', ...options], { cwd: root, encoding: 'utf8' });
  assert.equal(legacy.status, 0, legacy.stderr);
  const previous = readMathBuildManifest(JSON.parse(legacy.stdout).buildManifestRef, root, output);
  // The publication exchanges the existing generation, including obsolete outputs.
  fs.writeFileSync(path.join(output, 'obsolete.js'), '');
  const native = build();
  assert.equal(native.status, 0, native.stderr);
  const receipt = JSON.parse(native.stdout);
  assert.equal(receipt.bundleCount, MATH_RUNTIME_BUNDLES.length);
  const current = readMathBuildManifest(receipt.buildManifestRef, root, output);
  assert.deepEqual(current.source, previous.source);
  assert.deepEqual(current.bundles, previous.bundles);
  assert.equal(fs.existsSync(path.join(output, 'obsolete.js')), false);
  assert.equal(fs.statSync(receipt.buildManifestRef).mode & 0o777, 0o400);
  const help = spawnSync(process.execPath, [path.join(output, 'math-solver.js'), '--help'], {
    cwd: root,
    encoding: 'utf8',
  });
  assert.equal(help.status, 0, help.stderr);
  assert.match(help.stdout, /Usage: theorem-os run/);

  // Prepare with the same freshly frozen runtime from both CLI entries.
  const challenge = path.join(directory, 'Challenge.lean'),
    pool = path.join(directory, 'pool');
  fs.writeFileSync(challenge, 'namespace Fixture\ndef chosen : Nat := 2\nend Fixture\n');
  const autoFlags = [
    '--phase',
    'prepare',
    '--challenge-id',
    'example',
    '--challenge-file',
    challenge,
    '--environment',
    'standard',
    '--pool',
    pool,
    '--build-manifest',
    receipt.buildManifestRef,
    '--definition-targets',
    'Fixture.chosen',
    '--profile',
    directory,
    '--prover-max-total-tokens',
    '12000',
  ];
  const harness = path.join(directory, 'fake-harness');
  fs.writeFileSync(harness, '#!/bin/sh\nexit 3\n', { mode: 0o700 });
  fs.writeFileSync(
    path.join(directory, 'opencode.json'),
    JSON.stringify({
      provider: { custom: { options: { baseURL: '{env:EXAMPLE_URL}', apiKey: '{env:EXAMPLE_TOKEN}' } } },
    }),
  );
  fs.writeFileSync(path.join(directory, 'settings.json'), '{}');
  fs.writeFileSync(
    path.join(directory, 'cli.json'),
    JSON.stringify({
      schema: 'theorem-os.cli-harness.v1',
      executable: harness,
      args: ['{model}'],
      configurationFiles: ['settings.json'],
      inheritEnvironment: ['EXAMPLE_URL', 'EXAMPLE_TOKEN'],
      sealedRole: {
        provider: { wireApi: 'responses', baseUrl: 'https://example.invalid/v1', apiKeyEnvironment: 'EXAMPLE_TOKEN' },
        client: { baseUrlEnvironment: 'EXAMPLE_URL', apiKeyEnvironment: 'EXAMPLE_TOKEN' },
        runtime: {
          interpreter: '/bin/sh',
          resources: [{ source: path.join(directory, 'settings.json'), target: '/opt/harness/resources/config.json' }],
        },
      },
    }),
  );
  const variants = [
    ['--harness', 'cli', '--model', 'fixture', '--prover-harness', 'cli', '--prover-harness-profile', directory],
    [],
    ['--harness', 'codex', '--harness-executable', harness],
    [
      '--harness',
      'opencode',
      '--model',
      'custom/model',
      '--harness-executable',
      harness,
      '--prover-harness',
      'claude-code',
      '--prover-harness-profile',
      directory,
      '--prover-harness-executable',
      harness,
    ],
  ];
  for (const [i, flags] of variants.entries()) {
    const prepared = ['native', 'source'].map(entry => {
      const dest = path.join(directory, 'prepared-' + entry + i);
      const args = [...autoFlags, ...flags, '--directory', dest];
      const result =
        entry === 'native'
          ? spawnSync(binary, ['auto-library', ...args], {
              cwd: root,
              encoding: 'utf8',
              env: { ...process.env, PATH: '', THEOREMOS_LIBRARY_HOST_CONFIG: undefined },
            })
          : spawnSync(process.execPath, ['scripts/mathematics/autoLibrary.ts', ...args], {
              cwd: root,
              encoding: 'utf8',
              env: { ...process.env, THEOREMOS_LIBRARY_HOST_CONFIG: undefined },
            });
      assert.equal(result.status, 0, result.stderr);
      const request = JSON.parse(fs.readFileSync(path.join(dest, 'request.json'), 'utf8'));
      assert.equal(request.buildId, JSON.parse(result.stdout).buildId);
      assert.equal(fs.statSync(path.join(dest, 'request.json')).mode & 0o777, 0o400);
      assert.equal(request.prover.maxTotalTokens, 12000);
      delete request.buildId;
      return request;
    });
    assert.deepEqual(prepared[0], prepared[1]);
  }

  // Exercise the public package fallback: the source host must load the frozen addon before its command.
  fs.mkdirSync(path.join(root, 'apps'), { recursive: true });
  fs.cpSync(path.join(checkout, 'apps/web'), path.join(root, 'apps/web'), { recursive: true });
  const workflow = (command: string, args: string[], env = process.env) =>
    spawnSync(binary, ['__package', path.join(root, 'bin/math.ts'), command, ...args], {
      cwd: root,
      encoding: 'utf8',
      env,
    });
  for (const command of ['formalize', 'evaluate-formalization']) {
    const help = workflow(command, ['--help']);
    assert.equal(help.status, 0, help.stderr);
  }
  const toolchain = getLeanTaskEnvironment('standard').toolchain.replaceAll('/', '--').replace(':', '---');
  const leanBin = path.join(os.homedir(), '.elan/toolchains', toolchain, 'bin');
  if (fs.existsSync(path.join(leanBin, 'lean'))) {
    const job = path.join(directory, 'formalize-replay');
    const envFile = path.join(directory, 'formalize.env');
    fs.writeFileSync(envFile, '');
    const run = workflow(
      'formalize',
      ['--phase', 'replay', '--directory', job, '--build-manifest', receipt.buildManifestRef],
      {
        ...process.env,
        PATH: [leanBin, '/usr/bin', '/bin'].join(path.delimiter),
        DEEPSCIENTIST_MATH_ENV_FILE: envFile,
      },
    );
    assert.equal(run.status, 0, run.stderr + run.stdout);
    const report = JSON.parse(run.stdout);
    assert.equal(report.status, 'approved');
    assert.equal(report.rounds, 3);
    assert.equal(report.modelInvoked, false);
    const rounds = fs
      .readdirSync(job)
      .filter(name => name.startsWith('round-'))
      .sort();
    const failure = (index: number) =>
      JSON.parse(fs.readFileSync(path.join(job, rounds[index]!, 'failure.json'), 'utf8')).error;
    assert.match(failure(0), /formalization_elaboration_failed/);
    assert.match(failure(1), /formalization_semantic/);
    const inspect = spawnSync(
      binary,
      ['__package', path.join(root, 'bin/math.ts'), 'formalize', '--phase', 'inspect', '--directory', job],
      {
        cwd: root,
        encoding: 'utf8',
        env: { ...process.env, PATH: '' },
      },
    );
    assert.equal(inspect.status, 0, inspect.stderr);
    assert.deepEqual(JSON.parse(inspect.stdout).artifact.targets, ['left', 'right']);
    assert(fs.existsSync(path.join(job, 'workspace', 'active-problem.json')));
    const reference = path.join(directory, 'formalize-hosted-replay');
    const oldHost = (args: string[]) =>
      spawnSync(process.execPath, ['scripts/mathematics/formalize.ts', ...args], {
        cwd: root,
        encoding: 'utf8',
        env: {
          ...process.env,
          PATH: [leanBin, '/usr/bin', '/bin'].join(path.delimiter),
          DEEPSCIENTIST_MATH_ENV_FILE: envFile,
        },
      });
    const restored = oldHost(['--phase', 'inspect', '--directory', job]);
    assert.equal(restored.status, 0, restored.stderr);
    assert.equal(JSON.parse(restored.stdout).artifact.valid, true);
    const hosted = oldHost([
      '--phase',
      'replay',
      '--directory',
      reference,
      '--build-manifest',
      receipt.buildManifestRef,
    ]);
    assert.equal(hosted.status, 0, hosted.stderr + hosted.stdout);
    const oldRounds = fs
      .readdirSync(reference)
      .filter(name => name.startsWith('round-'))
      .sort();
    const normalized = (s: string, work: string, names: string[]) =>
      names.reduce((value, name, i) => value.replaceAll(path.join(work, name), '<round-' + i + '>'), s);
    for (const [index, name] of rounds.entries()) {
      const left = path.join(job, name),
        right = path.join(reference, oldRounds[index]!);
      for (const role of fs.readdirSync(right).filter(slot => fs.existsSync(path.join(right, slot, 'ROLE.md')))) {
        for (const file of ['ROLE.md', 'INPUT.json', 'OUTPUT.schema.json', 'OUTPUT.json']) {
          const actual = fs.readFileSync(path.join(left, role, file), 'utf8'),
            expected = fs.readFileSync(path.join(right, role, file), 'utf8');
          assert.equal(
            normalized(actual, job, rounds),
            normalized(expected, reference, oldRounds),
            name + '/' + role + '/' + file,
          );
        }
      }
    }
    const retried = workflow(
      'formalize',
      ['--phase', 'replay', '--directory', job, '--build-manifest', receipt.buildManifestRef],
      { ...process.env, PATH: '' },
    );
    assert.equal(retried.status, 1);
    assert.match(retried.stderr, /formalization_directory_exists/);
  }
  const pinFile = path.join(output, 'theoremos-process.sha256');
  const pin = fs.readFileSync(pinFile);
  fs.unlinkSync(pinFile);
  fs.writeFileSync(pinFile, '0'.repeat(64) + '\n', { mode: 0o444 });
  const changedAddon = workflow('formalize', [
    '--phase',
    'run',
    '--directory',
    path.join(directory, 'missing-request'),
  ]);
  assert.equal(changedAddon.status, 1);
  assert.match(changedAddon.stderr, /math_native_process_digest_invalid/);
  fs.unlinkSync(pinFile);
  fs.writeFileSync(pinFile, pin, { mode: 0o444 });

  const fixture = path.join(root, 'scripts/mathematics/runMathProof.ts');
  const original = fs.readFileSync(fixture);
  fs.appendFileSync(fixture, '\nimport "electron/main";\n');
  assert.throws(() => readMathBuildManifest(receipt.buildManifestRef, root, output), /math_build_source_changed/);
  const rejected = build();
  assert.equal(rejected.status, 1, rejected.stderr);
  assert.match(rejected.stderr, /Desktop dependency is forbidden: electron\/main/);
  fs.writeFileSync(fixture, original);
  assert.deepEqual(readMathBuildManifest(receipt.buildManifestRef, root, output), current);
  assert.equal(fs.readdirSync(path.join(directory, 'state/builds')).length, 2);
  fs.appendFileSync(path.join(output, 'search-lean.js'), '\nconsole.log("changed")');
  assert.throws(() => readMathBuildManifest(receipt.buildManifestRef, root, output), /math_build_artifact_changed/);
  console.log(
    'Native build produced byte-identical runtime bundles and a compatible frozen manifest; failed compilation preserved the previous generation.',
  );
} finally {
  fs.rmSync(directory, { recursive: true, force: true });
}
