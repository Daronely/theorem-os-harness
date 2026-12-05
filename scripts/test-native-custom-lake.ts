import assert from 'node:assert/strict';
import { execFile } from 'node:child_process';
import fs from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { promisify } from 'node:util';

const exec = promisify(execFile);
const selected = process.env.THEOREMOS_TEST_CLI;
assert(selected, 'Set THEOREMOS_TEST_CLI to the installed theorem-os binary');
const binary = fs.realpathSync(selected);
const cwd = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'native-custom-lake-')));
const elan = process.env.ELAN_HOME || path.join(os.homedir(), '.elan');
const lake = path.join(elan, 'toolchains/leanprover--lean4---v4.36.0/bin/lake');
const output = path.join(cwd, 'result.json');
const peerLog = path.join(cwd, 'peer.log');
const read = (file: string) => JSON.parse(fs.readFileSync(file, 'utf8'));
const provider = http.createServer((request, response) => {
  response.writeHead(request.method === 'HEAD' && request.url === '/v1/models' ? 200 : 404).end();
});

try {
  const home = path.join(cwd, 'home');
  const profile = path.join(cwd, 'profile');
  const fixture = path.join(cwd, 'package-fixture');
  const cache = path.join(fixture, '.lake/packages');
  const packageRoot = path.join(cache, 'custom');
  const workspace = path.join(cwd, 'workspace');
  const source = path.join(cwd, 'draft.lean');
  const proof = path.join(cwd, 'proof.lean');
  const task = path.join(cwd, 'task.md');
  const peer = path.join(cwd, 'peer');
  const turns = path.join(cwd, 'turns');
  for (const dir of [home, profile, packageRoot]) fs.mkdirSync(dir, { recursive: true });
  const env = {
    PATH: '/usr/bin:/bin',
    HOME: home,
    ELAN_HOME: elan,
    CODEX_HOME: profile,
    XDG_STATE_HOME: path.join(cwd, 'state'),
    DEEPSCIENTIST_MATH_ENV_FILE: path.join(cwd, 'no.env'),
    DEEPSCIENTIST_MATH_TRUSTED_CACHE_ROOTS: cache,
    TMPDIR: cwd,
    FIXTURE_REPLAY_PROOF: proof,
    FIXTURE_TURNS: turns,
    FIXTURE_LOG: peerLog,
  };
  const invoke = (...args: string[]) => exec(binary, args, { cwd, env, timeout: 90_000 });
  const git = (...args: string[]) => exec('git', args, { cwd: packageRoot, env });
  const toolchain = 'leanprover/lean4:v4.36.0\n';
  fs.writeFileSync(path.join(packageRoot, 'lean-toolchain'), toolchain);
  fs.writeFileSync(path.join(packageRoot, '.gitignore'), '/.lake/\n');
  fs.writeFileSync(path.join(packageRoot, 'lakefile.toml'), 'name = "custom"\n\n[[lean_lib]]\nname = "Custom"\n');
  const packageSource = path.join(packageRoot, 'Custom.lean');
  const packageOriginal = 'def customValue : Nat := 37\n';
  const url = 'https://example.invalid/custom.git';
  fs.writeFileSync(packageSource, packageOriginal);
  // Include Lake's generated empty lockfile in the package's Git pin.
  await exec(lake, ['build', 'Custom'], { cwd: packageRoot, env, timeout: 30_000 });
  await git('init', '--quiet');
  await git('remote', 'add', 'origin', url);
  await git('add', '.');
  await git('-c', 'user.name=TheoremOS', '-c', 'user.email=fixture@localhost', 'commit', '-qm', 'Pin fixture');
  const rev = (await git('rev-parse', 'HEAD')).stdout.trim();

  fs.writeFileSync(
    path.join(fixture, 'lakefile.toml'),
    `name = "theorem_os_problem"\n[[require]]\nname = "custom"\ngit = "${url}"\nrev = "${rev}"\n\n[[lean_lib]]\nname = "Submission"\n`,
  );
  const lock = path.join(fixture, 'lake-manifest.json');
  const manifest = {
    version: '1.2.0',
    name: 'theorem_os_problem',
    packagesDir: '.lake/packages',
    lakeDir: '.lake',
    packages: [
      {
        name: 'custom',
        type: 'git',
        url,
        rev,
        inputRev: rev,
        configFile: 'lakefile.toml',
        inherited: false,
        scope: '',
      },
    ],
  };
  fs.writeFileSync(lock, JSON.stringify(manifest));
  const theorem = 'import Custom\n\ntheorem fixture : customValue = 37 := by ';
  fs.writeFileSync(source, theorem + 'sorry\n');
  fs.writeFileSync(proof, theorem + 'rfl\n');
  fs.writeFileSync(task, 'Prove the equality from the pinned local dependency.\n');
  await new Promise<void>(resolve => provider.listen(0, '127.0.0.1', resolve));
  const address = provider.address();
  assert(address && typeof address !== 'string');
  fs.writeFileSync(
    path.join(profile, 'config.toml'),
    'model_provider = "offline_fixture"\n[model_providers.offline_fixture]\n' +
      `base_url = "http://127.0.0.1:${address.port}/v1"\n`,
  );
  fs.copyFileSync(new URL('../tests/fixtures/native-independent-peer.py', import.meta.url), peer);
  fs.chmodSync(peer, 0o700);
  const bootstrap = [
    'bootstrap-lean-task',
    '--source',
    source,
    '--task-file',
    task,
    '--workspace',
    workspace,
    '--lake-project',
    fixture,
  ];
  fs.writeFileSync(lock, JSON.stringify({ ...manifest, packages: [{ ...manifest.packages[0], rev: 'main' }] }));
  await assert.rejects(invoke(...bootstrap), /math_statement_requires_git_pinned_packages/);
  assert(!fs.existsSync(workspace));
  fs.writeFileSync(lock, JSON.stringify(manifest));
  const receipt = JSON.parse((await invoke(...bootstrap)).stdout);
  assert(receipt.lakeProject.lakefile && receipt.lakeProject.manifest);
  const { buildManifestRef } = JSON.parse((await invoke('build', '--native-only')).stdout);
  const run = [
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
    '70',
  ];
  fs.writeFileSync(packageSource, 'def customValue : Nat := 0\n');
  await assert.rejects(invoke(...run, '--startup-only'));
  assert.match(read(output).reason, /math_statement_pinned_packages_unavailable/);
  fs.writeFileSync(packageSource, packageOriginal);
  await invoke(...run, '--startup-only', '--resume');
  assert.equal(read(output).status, 'prepared');
  const runtime = path.dirname(read(output).stateFile);
  const statement = read(path.join(runtime, 'statement-diagnostics.json'));
  assert.equal(statement.exitCode, 0);
  assert.equal(statement.commit, receipt.baseCommit);
  assert.equal(fs.existsSync(turns), false);
  await invoke(...run, '--resume');
  const solved = read(output);
  assert.equal(solved.status, 'evaluated_passed');
  const state = read(solved.stateFile);
  assert.equal(state.check.packageSourceDigest, statement.packageSourceDigest);
  const verified = solved.evaluator.verification;
  assert.equal(verified.packageSourceDigest, state.check.packageSourceDigest);
  assert.notEqual(verified.verification.sessionId, state.check.verification.sessionId);

  await invoke(...run, '--resume');
  assert.deepEqual(read(output), solved);
  fs.writeFileSync(packageSource, 'def customValue : Nat := 0\n');
  await assert.rejects(invoke(...run, '--resume'), /math_statement_pinned_packages_unavailable/);
  fs.writeFileSync(packageSource, packageOriginal);
  assert.equal(fs.readFileSync(turns, 'utf8').trim().split('\n').length, 1);
  console.log('The installed CLI prepared and independently verified a proof with a Git-pinned Lake package.');
} catch (error) {
  if (fs.existsSync(output)) console.error(read(output).reason);
  if (fs.existsSync(peerLog)) console.error(fs.readFileSync(peerLog, 'utf8'));
  throw error;
} finally {
  provider.close();
  fs.rmSync(cwd, { recursive: true, force: true });
}
