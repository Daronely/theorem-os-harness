import assert from 'node:assert/strict';
import { execFile } from 'node:child_process';
import fs from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { promisify } from 'node:util';
import { writeLibraryHostFixture } from '../tests/helpers/libraryHostFixture';
import { mathDigest } from '../src/math/mathRuntimeIo';

const exec = promisify(execFile);
const binaryPath = process.env.THEOREMOS_TEST_CLI;
const packages = process.env.THEOREMOS_TEST_LEAN436_PACKAGES;
assert(binaryPath && packages, 'Set THEOREMOS_TEST_CLI and THEOREMOS_TEST_LEAN436_PACKAGES');
const binary = fs.realpathSync(binaryPath);
const cwd = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'native-host-library-')));
const read = (file: string) => JSON.parse(fs.readFileSync(file, 'utf8'));
const provider = http.createServer((request, response) => {
  response.writeHead(request.method === 'HEAD' && request.url === '/v1/models' ? 200 : 404).end();
});

try {
  await new Promise<void>(resolve => provider.listen(0, '127.0.0.1', resolve));
  const address = provider.address();
  assert(address && typeof address !== 'string');
  const source = path.join(cwd, 'draft.lean');
  const proof = path.join(cwd, 'proof.lean');
  const task = path.join(cwd, 'task.md');
  const workspace = path.join(cwd, 'workspace');
  const output = path.join(cwd, 'result.json');
  const target = path.join(cwd, 'target.json');
  const peer = path.join(cwd, 'peer');
  const profile = path.join(cwd, 'profile');
  const home = path.join(cwd, 'home');
  const log = path.join(cwd, 'turns');
  const theorem = 'import Submission.Library.TheoremOS.Fixture.D\n\ntheorem packed : True := by ';
  const draft = theorem + 'sorry\n';
  fs.writeFileSync(source, draft);
  fs.writeFileSync(proof, theorem + 'exact TheoremOS.Fixture.d\n');
  fs.writeFileSync(task, 'Prove True using the selected library.\n');
  fs.mkdirSync(home);
  fs.mkdirSync(profile);
  fs.copyFileSync(new URL('../tests/fixtures/native-independent-peer.py', import.meta.url), peer);
  fs.chmodSync(peer, 0o700);
  fs.writeFileSync(
    path.join(profile, 'config.toml'),
    'model_provider = "offline_fixture"\n[model_providers.offline_fixture]\n' +
      `base_url = "http://127.0.0.1:${address.port}/v1"\n`,
  );
  const statement = JSON.stringify({
    schema: 'deepscientist.mathematics.lean-statement.v1',
    statement: draft.trim(),
    assumptions: [],
  });
  const taskId = 'lean-task-' + mathDigest(statement).slice(0, 16);
  const { configPath } = writeLibraryHostFixture(
    path.join(cwd, 'host'),
    [{ taskId, selection: { mode: 'mapped', exclusionKeys: ['FixtureTask'] } }],
    false,
    'mathlib',
  );
  const env = {
    PATH: '/usr/bin:/bin',
    HOME: home,
    ELAN_HOME: process.env.ELAN_HOME || path.join(os.homedir(), '.elan'),
    CODEX_HOME: profile,
    XDG_STATE_HOME: path.join(cwd, 'state'),
    DEEPSCIENTIST_MATH_ENV_FILE: path.join(cwd, 'no.env'),
    DEEPSCIENTIST_MATH_TRUSTED_CACHE_ROOTS: fs.realpathSync(packages),
    THEOREMOS_LIBRARY_HOST_CONFIG: configPath,
    TMPDIR: cwd,
    FIXTURE_REPLAY_PROOF: proof,
    FIXTURE_TURNS: log,
  };
  const invoke = (...args: string[]) => exec(binary, args, { cwd, env, timeout: 120_000 });
  const receipt = JSON.parse(
    (
      await invoke(
        'bootstrap-lean-task',
        '--environment',
        'mathlib',
        '--workspace',
        workspace,
        '--source',
        source,
        '--task-file',
        task,
      )
    ).stdout,
  );
  const { buildManifestRef } = JSON.parse((await invoke('build', '--native-only')).stdout);
  const args = [
    'run',
    '--workers',
    '1',
    '--workspace',
    workspace,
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
    '90',
  ];
  await invoke(...args, '--startup-only');
  const prepared = read(read(output).stateFile);
  assert.deepEqual(prepared.problem.libraryBinding, receipt.libraryBinding);
  assert.deepEqual(
    Object.keys(prepared.problem.frozenFiles).sort(),
    ['D', 'E'].map(name => `Submission/Library/TheoremOS/Fixture/${name}.lean`),
  );
  const project = path.join(prepared.worktree, prepared.problem.projectRelative);
  assert.deepEqual(fs.readdirSync(path.join(project, 'Submission/Library/TheoremOS/Fixture')).sort(), [
    'D.lean',
    'E.lean',
  ]);
  await invoke(...args.map(value => (value === output ? target : value)), '--startup-only');
  await assert.rejects(
    invoke('continuation-seed', '--source-run', output, '--run', target, '--build-manifest', buildManifestRef),
    /library_knowledge_history_unauthorized/,
  );
  await invoke(...args, '--resume');
  const result = read(output);
  assert.equal(result.status, 'evaluated_passed');
  assert.equal(result.evaluator.verification.verification.results[0].theoremName, 'packed');
  await invoke(...args, '--resume');
  assert.deepEqual(read(output), result);
  fs.appendFileSync(configPath, '\n');
  await assert.rejects(invoke(...args, '--resume'), /library_host_binding_changed/);
  assert.equal(fs.readFileSync(log, 'utf8').trim().split('\n').length, 1);
  console.log(
    'Rust used the selected library closure, accepted the proof in Lean, and refused unauthorized history and resume.',
  );
} catch (error) {
  if (fs.existsSync(path.join(cwd, 'result.json'))) console.error(read(path.join(cwd, 'result.json')));
  throw error;
} finally {
  provider.close();
  fs.rmSync(cwd, { recursive: true, force: true });
}
