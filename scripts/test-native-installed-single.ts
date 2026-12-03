import assert from 'node:assert/strict';
import { execFile } from 'node:child_process';
import fs from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { promisify } from 'node:util';

const exec = promisify(execFile);
const configured = process.env.THEOREMOS_TEST_CLI;
assert(configured, 'Set THEOREMOS_TEST_CLI to the installed theorem-os binary');
const binary = fs.realpathSync(configured);
const cwd = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'native-installed-single-')));
const profile = path.join(cwd, 'profile');
const proof = path.join(cwd, 'proof.lean');
const output = path.join(cwd, 'result.json');
const peer = path.join(cwd, 'peer');
const turns = path.join(cwd, 'turns');
const home = path.join(cwd, 'home');
const env = {
  PATH: '/usr/bin:/bin',
  HOME: home,
  ELAN_HOME: process.env.ELAN_HOME || path.join(os.homedir(), '.elan'),
  CODEX_HOME: profile,
  XDG_STATE_HOME: path.join(cwd, 'state'),
  DEEPSCIENTIST_MATH_ENV_FILE: path.join(cwd, 'no.env'),
  TMPDIR: cwd,
  FIXTURE_REPLAY_PROOF: proof,
  FIXTURE_TURNS: turns,
};
const invoke = (...args: string[]) => exec(binary, args, { cwd, env, timeout: 90_000 });
const read = (file: string) => JSON.parse(fs.readFileSync(file, 'utf8'));
const provider = http.createServer((request, response) => {
  response.writeHead(request.method === 'HEAD' && request.url === '/v1/models' ? 200 : 404).end();
});

try {
  await new Promise<void>(resolve => provider.listen(0, '127.0.0.1', resolve));
  const address = provider.address();
  assert(address && typeof address !== 'string');
  fs.mkdirSync(home);
  fs.mkdirSync(profile);
  fs.copyFileSync(new URL('../tests/fixtures/native-independent-peer.py', import.meta.url), peer);
  fs.chmodSync(peer, 0o700);
  fs.writeFileSync(
    path.join(profile, 'config.toml'),
    'model_provider = "offline_fixture"\n[model_providers.offline_fixture]\n' +
      `base_url = "http://127.0.0.1:${address.port}/v1"\n`,
  );
  const source = path.join(cwd, 'draft.lean');
  const pack = path.join(cwd, 'pack.json');
  const task = path.join(cwd, 'task.md');
  const work = path.join(cwd, 'work');
  const declaration =
    'import Submission.Library.Fixture.Bump\n' + 'theorem packed (n : Nat) : Fixture.bump n = n + 1 := by ';
  fs.writeFileSync(source, declaration + 'sorry\n');
  fs.writeFileSync(proof, declaration + 'exact Fixture.bump_spec n\n');
  fs.writeFileSync(task, 'Prove the property of the frozen bump definition.\n');
  fs.writeFileSync(
    pack,
    JSON.stringify({
      schema: 'theorem-os.library-pack.v1',
      modules: [
        {
          file: 'Submission/Library/Fixture/Bump.lean',
          source:
            'namespace Fixture\ndef bump (n : Nat) : Nat := n + 1\n' +
            'theorem bump_spec (n : Nat) : bump n = n + 1 := by rfl\nend Fixture\n',
          origin: { kind: 'upstream', repository: 'fixture', commit: 'a'.repeat(40), file: 'Fixture/Bump.lean' },
        },
      ],
    }),
  );
  const bootstrapped = await invoke(
    'bootstrap-lean-task',
    '--environment',
    'standard',
    '--source',
    source,
    '--workspace',
    work,
    '--task-file',
    task,
    '--library-pack',
    pack,
  );
  const original = JSON.parse(bootstrapped.stdout);
  const { buildManifestRef } = JSON.parse((await invoke('build', '--native-only')).stdout);
  const manifest = read(buildManifestRef);
  assert.equal(manifest.schema, 'theorem-os.native-build-manifest.v1');
  assert.equal(manifest.sourceRoot, path.dirname(binary));

  const args = [
    'run',
    '--workers',
    '1',
    '--workspace',
    work,
    '--task-file',
    task,
    '--output',
    output,
    '--build-manifest',
    buildManifestRef,
    '--codex',
    peer,
    '--check-statement',
    '--max-turns',
    '1',
    '--max-run-seconds',
    '70',
    '--max-turn-seconds',
    '50',
  ];
  await invoke(...args, '--startup-only');
  const prepared = read(output);
  assert.equal(prepared.status, 'prepared');
  assert.equal(read(prepared.stateFile).turns, 0);
  assert.equal(fs.existsSync(turns), false);
  await invoke(...args, '--resume');
  const result = read(output);
  assert.equal(result.status, 'evaluated_passed');
  assert.equal(result.evaluator.method, 'host-lean-kernel-all-targets');
  const state = read(result.stateFile);
  const checked = result.evaluator.verification;
  assert.equal(checked.commit, state.check.commit);
  assert.notEqual(checked.verification.sessionId, state.check.verification.sessionId);
  assert.equal(checked.verification.results[0].theoremName, 'packed');
  for (const name of ['statement-diagnostics.json', 'library-pack-diagnostics.json']) {
    const report = read(path.join(path.dirname(result.stateFile), name));
    assert.equal(report.commit, original.baseCommit);
    assert.equal(report.exitCode, 0);
  }
  const saved = fs.readFileSync(result.stateFile);
  await invoke(...args, '--resume');
  assert.deepEqual(read(output), result);
  assert.deepEqual(fs.readFileSync(result.stateFile), saved);
  assert.equal(fs.readFileSync(turns, 'utf8').trim().split('\n').length, 1);
  console.log(
    'Installed Rust CLI used the frozen library pack, passed independent Lean acceptance, and resumed the same result.',
  );
} catch (error) {
  if (fs.existsSync(output)) console.error(JSON.stringify(read(output)));
  throw error;
} finally {
  provider.close();
  fs.rmSync(cwd, { recursive: true, force: true });
}
