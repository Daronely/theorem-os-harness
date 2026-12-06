import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { build } from 'esbuild';
import { afterAll, afterEach, beforeAll, beforeEach, expect, it } from 'vitest';
import { PANTOGRAPH_MANIFEST_ENV } from '../src/math/pantographSession';
import { writeWorkerProject } from '../src/solver/workerProject';
import { makeTacticProbeFixture } from './fixtures/tacticProbe';

const dispatcher = path.resolve('bin/math.ts');
let testRoot: string, cli: string, directory: string;
let fixture: ReturnType<typeof makeTacticProbeFixture>;
beforeAll(async () => {
  testRoot = fs.mkdtempSync(path.join(os.tmpdir(), 'tactic-probe-cli-'));
  cli = path.join(testRoot, 'tactic-probe.mjs');
  await build({
    entryPoints: ['scripts/mathematics/tacticProbe.ts'],
    outfile: cli,
    bundle: true,
    format: 'esm',
    platform: 'node',
    loader: { '.lean': 'text', '.py': 'text' },
    banner: {
      js: "import { createRequire } from 'node:module'; const require = createRequire(import.meta.url); const __dirname = import.meta.dirname;",
    },
    plugins: [
      {
        name: 'disposable-lease',
        setup(builder) {
          // Exercise the real CLI, manifest reader, and protocol child without a sealed mount.
          builder.onResolve({ filter: /^\.\/mathProofEnvironment$/ }, ({ importer }) =>
            importer.endsWith('/pantographSession.ts') ? { path: 'lease', namespace: 'probe-fixture' } : undefined,
          );
          builder.onLoad({ filter: /^lease$/, namespace: 'probe-fixture' }, () => ({
            contents: `
              export const MATH_PROOF_ENVIRONMENT_SANDBOX_ENV = 'DEEPSCIENTIST_MATH_PROOF_ENVIRONMENT_SANDBOX';
              export async function acquireMathProofEnvironmentLease(project, env) {
                return { packagesRoot: env.FIXTURE_PACKAGES, release: async () => {} };
              }
            `,
          }));
        },
      },
    ],
  });
});
beforeEach(() => {
  directory = fs.mkdtempSync(path.join(testRoot, 'project-'));
  fixture = makeTacticProbeFixture(directory);
});
afterEach(() => {
  if (fs.existsSync(fixture.pidFile)) {
    const pid = Number(fs.readFileSync(fixture.pidFile, 'utf8'));
    expect(() => process.kill(pid, 0)).toThrow();
  }
});
afterAll(() => fs.rmSync(testRoot, { recursive: true, force: true }));

const run = (args: string[], env = fixture.env) =>
  spawnSync(process.execPath, [cli, ...args], {
    cwd: directory,
    env,
    encoding: 'utf8',
    timeout: 10_000,
  });
const targetArgs = () => ['--workspace', fixture.project, '--file', 'Probe.lean', '--declaration', 'Fixture.target'];

it('exposes source dispatcher help and documents advisory output and exit status', () => {
  const result = spawnSync('bun', [dispatcher, 'tactic-probe', '--help'], {
    cwd: directory,
    env: fixture.env,
    encoding: 'utf8',
    timeout: 10_000,
  });
  expect(result.status, result.stderr).toBe(0);
  expect(result.stdout).toContain('Usage: theorem-os tactic-probe');
  expect(result.stdout).toContain('Exit 0: closed or progressed.');
  expect(result.stdout).toContain('Exit 2: invalid usage.');
  expect(result.stdout).toContain('Results are advisory.');
});

it('prints compact goals, branch outcomes, suggestions, and the closing script', () => {
  const result = run([
    ...targetArgs(),
    '--tactic',
    'intro n',
    '--json',
    JSON.stringify({ branches: [{ name: 'finish', tactics: ['intro n', 'exact?'] }] }),
    '--brief',
  ]);
  expect(result.status, result.stderr).toBe(0);
  expect(result.stdout).toContain('Initial goals:\n⊢ (n : Nat) → n + 0 = n');
  expect(result.stdout).toContain('intro n: progressed');
  expect(result.stdout).toContain('Remaining goals:');
  expect(result.stdout).toContain('⊢ n + 0 = n');
  expect(result.stdout).toContain('finish: closed');
  expect(result.stdout).toContain('Try this: exact Nat.add_zero n');
  expect(result.stdout).toContain('Closed proof:\nby\n  intro n\n  exact?');
});

it('resolves a nested worktree and reads branch JSON from a file', () => {
  writeWorkerProject(directory, 'project');
  fs.writeFileSync(path.join(directory, 'branches.json'), JSON.stringify({ branches: [{ tactics: ['intro n'] }] }));
  const result = run([
    '--worktree',
    '.',
    '--file',
    'project/Probe.lean',
    '--goal',
    '∀ n : Nat, n + 0 = n',
    '--context',
    'Fixture.target',
    '--input',
    'branches.json',
  ]);
  expect(result.status, result.stderr).toBe(0);
  expect(JSON.parse(result.stdout)).toMatchObject({
    advisory: true,
    classification: 'progressed',
    branches: [{ classification: 'progressed' }],
  });
  expect(fixture.requests()).toContainEqual({ cmd: 'goal.start', payload: { expr: '∀ n : Nat, n + 0 = n' } });
});

it('uses the current worktree and normalizes a prefixed scratch probe', () => {
  writeWorkerProject(directory, 'project');
  const scratch = path.join(fixture.project, '.scratch/tmp');
  fs.mkdirSync(scratch, { recursive: true });
  fs.copyFileSync(path.join(fixture.project, 'Probe.lean'), path.join(scratch, 'Probe.lean'));
  const result = run([
    '--file',
    'project/.scratch/tmp/Probe.lean',
    '--declaration',
    'Fixture.target',
    '--tactic',
    'intro n',
  ]);
  expect(result.status, result.stderr).toBe(0);
  expect(JSON.parse(result.stdout)).toMatchObject({ classification: 'progressed' });
});

it('rejects path traversal and symlinks before starting Pantograph', () => {
  fs.writeFileSync(path.join(directory, 'Outside.lean'), 'theorem outside : True := by trivial');
  fs.symlinkSync(path.join(directory, 'Outside.lean'), path.join(fixture.project, 'Linked.lean'));
  for (const file of ['../Outside.lean', 'Linked.lean']) {
    const result = run(['--workspace', fixture.project, '--file', file, '--goal', 'True', '--tactic', 'trivial']);
    expect(result.status, result.stderr).toBe(1);
    expect(JSON.parse(result.stdout)).toMatchObject({ advisory: true, classification: 'source' });
    expect(fs.existsSync(fixture.pidFile)).toBe(false);
  }
});

it('requires worker metadata for --worktree', () => {
  fs.writeFileSync(
    path.join(directory, 'COOPERATION.json'),
    JSON.stringify({
      researchDelivery: { projectRelative: 'project' },
    }),
  );
  const result = run(['--worktree', '.', '--file', 'Probe.lean', '--goal', 'True', '--tactic', 'trivial']);
  expect(result.status, result.stderr).toBe(1);
  expect(JSON.parse(result.stdout)).toMatchObject({
    classification: 'source',
    error: { message: expect.stringContaining('.scratch/worker-project.json') },
  });
  expect(fs.existsSync(fixture.pidFile)).toBe(false);
  const implicit = run(['--file', 'Probe.lean', '--goal', 'True', '--tactic', 'trivial']);
  expect(implicit.status, implicit.stderr).toBe(2);
  expect(JSON.parse(implicit.stdout)).toMatchObject({ classification: 'usage' });
});

it('distinguishes backend unavailability, an all-failed probe, and invalid usage', () => {
  const unavailable = run([...targetArgs(), '--tactic', 'rfl'], {
    ...fixture.env,
    [PANTOGRAPH_MANIFEST_ENV]: undefined,
  });
  expect(unavailable.status, unavailable.stderr).toBe(1);
  expect(JSON.parse(unavailable.stdout)).toMatchObject({
    classification: 'backend-unavailable',
    advisory: true,
    error: { code: 'pantograph_backend_unavailable' },
  });
  expect(fs.existsSync(fixture.pidFile)).toBe(false);
  const invalid = run([...targetArgs(), '--json', '{"branches":[{}]}']);
  expect(invalid.status, invalid.stderr).toBe(2);
  expect(JSON.parse(invalid.stdout)).toMatchObject({ classification: 'usage', advisory: true });
  const failed = run([...targetArgs(), '--tactic', 'fail']);
  expect(failed.status, failed.stderr).toBe(1);
  expect(JSON.parse(failed.stdout)).toMatchObject({
    classification: 'failed',
    branches: [{ classification: 'failed', steps: [{ error: expect.stringContaining('fixture tactic failed') }] }],
  });
});
