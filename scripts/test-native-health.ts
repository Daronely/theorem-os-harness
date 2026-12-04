// Exercise the worker's published health command with and without a dependency lease.
import assert from 'node:assert/strict';
import crypto from 'node:crypto';
import { spawn } from 'node:child_process';
import { text } from 'node:stream/consumers';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { canonicalMathJson } from '../src/math/mathRuntimeIo';

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'native-health-'));
const project = path.join(directory, 'project'),
  tools = path.join(directory, 'tools'),
  packages = path.join(directory, 'packages');
const socketPath = path.join(directory, 'lease.socket');
const sha = (s: string) => crypto.createHash('sha256').update(s).digest('hex');
const commands = [
  [process.execPath, path.join(repo, 'scripts/mathematics/checkLean.ts')],
  [path.join(repo, 'target/release/theorem-os'), 'check-lean'],
  [path.join(repo, 'target/release/theorem-os-agent'), 'check-lean'],
];
const env: Record<string, string> = {
  PATH: tools,
  HOME: directory,
  DEEPSCIENTIST_MATH_ENV_FILE: path.join(directory, 'absent.env'),
};
let count = 0,
  acknowledge = true,
  leases = 0;
const server = net.createServer(stream =>
  stream.once('data', message => {
    assert.deepEqual(JSON.parse(message.toString()), { token: 'disposable-frozen-lease' });
    leases++;
    stream.end(JSON.stringify({ ok: acknowledge }) + '\n');
  }),
);
async function compare(args: string[], additions: Record<string, string> = {}) {
  const results = [];
  for (const cmd of commands) {
    const proc = spawn(cmd[0]!, [...cmd.slice(1), ...args], {
      cwd: directory,
      env: { ...env, ...additions },
      stdio: ['ignore', 'pipe', 'pipe'],
    });
    const [exit, stdout, stderr] = await Promise.all([
      new Promise<number | null>((resolve, reject) => proc.once('error', reject).once('close', resolve)),
      text(proc.stdout),
      text(proc.stderr),
    ]);
    assert.ok(stdout, stderr);
    results.push({ exit, body: JSON.parse(stdout) });
  }
  for (const actual of results.slice(1)) assert.deepEqual(actual, results[0], args.join(' '));
  count++;
  return results[0]!;
}
const args = ['--workspace', project, '--health'];
try {
  for (const dir of [project, tools, packages, path.join(directory, '.scratch')]) fs.mkdirSync(dir);
  fs.writeFileSync(path.join(project, 'lean-toolchain'), 'v4.36.0');
  fs.writeFileSync(path.join(tools, 'lean'), '#!/bin/sh\necho "Lean (version 4.36.0, test)"\n', { mode: 0o700 });
  fs.writeFileSync(path.join(tools, 'lake'), '#!/bin/sh\nexit 90\n', { mode: 0o700 });
  assert.equal((await compare(args)).body.status, 'ready');
  fs.writeFileSync(
    path.join(directory, '.scratch/worker-project.json'),
    JSON.stringify({ schema: 'theorem-os.worker-project.v1', projectRelative: 'project' }),
  );
  assert.equal((await compare(['--worktree', directory, '--health'])).body.status, 'ready');
  assert.equal((await compare(['--worktree', project, '--health'])).body.error.code, 'math_worktree_root_required');
  assert.equal((await compare([...args, '--file', 'Test.lean'])).body.status, 'usage-error');
  assert.equal((await compare(args, { PATH: '' })).body.error.stage, 'toolchain');
  assert.equal(
    (await compare(args, { DEEPSCIENTIST_MATH_PROOF_ENVIRONMENT_SANDBOX: 'unused' })).body.error.stage,
    'proof-environment',
  );
  const stats = { files: 1, bytes: 12, publications: 1 };
  const metadata = canonicalMathJson({
    schema: 'deepscientist.math.proof-environment-inputs.v1',
    sourceCacheRoot: packages,
    sourceIdentity: 'c'.repeat(64),
    stats,
    config: {
      'lean-toolchain': sha('v4.36.0'),
      'lakefile.toml': null,
      'lakefile.lean': null,
      'lake-manifest.json': null,
      '.lake/package-overrides.json': null,
    },
  });
  fs.writeFileSync(path.join(packages, '.deepscientist-proof-environment.json'), metadata);
  const imageSha256 = 'a'.repeat(64),
    metadataHash = sha(metadata),
    identity = sha(canonicalMathJson({ imageSha256, metadataHash }));
  const stat = fs.statSync(packages, { bigint: true });
  const descriptor = {
    schema: 'deepscientist.math.proof-environment.v1',
    pid: process.pid,
    rootFd: 0,
    rootPath: `/proc/${process.pid}/fd/0`,
    startTime: 'unseen',
    device: String(stat.dev),
    inode: String(stat.ino),
    imageSha256,
    imageBytes: 1,
    seals: 15,
    metadataHash,
    identity,
    stats,
    leaseSocket: socketPath,
    leaseToken: 'disposable-frozen-lease',
  };
  const frozen = {
    DEEPSCIENTIST_MATH_PROOF_ENVIRONMENT: JSON.stringify(descriptor),
    DEEPSCIENTIST_MATH_PROOF_ENVIRONMENT_SANDBOX: JSON.stringify({
      schema: 'deepscientist.math.proof-environment-sandbox.v1',
      identity,
      rootPath: packages,
      leaseSocket: socketPath,
    }),
  };
  await new Promise<void>(resolve => server.listen(socketPath, resolve));
  const healthy = await compare(args, frozen);
  assert.equal(healthy.body.proofEnvironmentIdentity, identity);
  assert.equal(healthy.exit, 0);
  const probe = ['--workspace', project, '--file', 'Probe.lean'];
  fs.writeFileSync(path.join(project, 'Probe.lean'), 'theorem probe : True := by trivial\n');
  for (const invalid of [
    ['--type', 'True'],
    ['--expression', 'True.intro'],
    ['--context', 'probe', '--type', 'True', '--file', 'Extra.lean'],
    ['--type', 'True', '--context', 'probe', '--candidate', 'delivery:' + 'f'.repeat(64)],
  ])
    assert.equal((await compare([...probe, ...invalid], frozen)).body.status, 'usage-error');
  assert.equal(
    (await compare([...probe, '--type', 'True', '--context', 'unknown'], frozen)).body.classification,
    'tooling',
  );
  assert.equal(
    (await compare([...probe, '--type', ' '.repeat(10), '--context', 'probe'], frozen)).body.error.message,
    'math_type_diagnostics_input_invalid',
  );
  // Failed queries probe health again before reporting a tooling error.
  assert.equal(leases, 15);
  acknowledge = false;
  assert.equal((await compare(args, frozen)).body.error.stage, 'lease');
  fs.writeFileSync(path.join(project, 'lean-toolchain'), 'different');
  assert.equal((await compare(args, frozen)).body.error.stage, 'proof-environment');
  assert.equal(leases, 18);
  console.log(`Host and worker native diagnostics matched the source in ${count} scenarios.`);
} finally {
  if (server.listening) await new Promise<void>(resolve => server.close(() => resolve()));
  fs.rmSync(directory, { recursive: true, force: true });
}
