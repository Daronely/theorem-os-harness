import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import net from 'node:net';
import { execFile, spawnSync } from 'node:child_process';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  prepareMathProofEnvironment,
  mathProofEnvironmentWorkerEnvironment,
  resolveMathProofEnvironment,
  MATH_PROOF_ENVIRONMENT_ENV,
  MATH_PROOF_ENVIRONMENT_SANDBOX_ENV,
} from '../src/math/mathProofEnvironment';
import { projectMathematicsRuntimeEnvironment } from '../src/math/mathRuntimeEnvironment';
import { MATH_SEALED_ENVIRONMENT_HELPER } from '../src/math/mathSealedEnvironmentHelper';
import { MATH_WORKER_PERMISSION_PROFILE, mathWorkerPermissionConfig } from '../src/runtime/codexSession';
import { harnessReadRoots, hostPrivateRoots } from '../src/runtime/harnessProcess';
import { withMathRuntimeLease } from '../src/math/mathRuntimeIo';

vi.mock('../src/math/nativeProcess', async importOriginal => {
  const addon = process.env.THEOREMOS_TEST_PROCESS_ADDON;
  if (!addon) return importOriginal();
  const handle = { exports: {} };
  process.dlopen(handle, addon);
  return { nativeProcess: handle.exports };
});

describe.skipIf(process.platform !== 'linux')('proof environment tool preflight', () => {
  let directory: string;
  let tools: string;
  let project: string;
  let packages: string;
  beforeEach(() => {
    directory = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'proof-environment-tools-')));
    tools = path.join(directory, 'tools');
    project = path.join(directory, 'project');
    packages = path.join(directory, 'packages');
    for (const root of [tools, project, packages]) fs.mkdirSync(root);
    fs.writeFileSync(path.join(packages, 'Dependency.lean'), 'example : True := by trivial\n');
    for (const name of ['squashfuse', 'fusermount', 'mksquashfs']) {
      fs.writeFileSync(path.join(tools, name), '#!/bin/sh\nexit 99\n', { mode: 0o700 });
    }
  });
  afterEach(() => {
    vi.restoreAllMocks();
    fs.rmSync(directory, { recursive: true, force: true });
  });

  it.each(['squashfuse', 'fusermount', 'mksquashfs'])(
    'rejects missing %s before creating or copying a dependency snapshot',
    async name => {
      fs.unlinkSync(path.join(tools, name));
      const temporary = vi.spyOn(fs, 'mkdtempSync');
      const phases: string[] = [];
      await expect(
        prepareMathProofEnvironment(project, packages, {
          env: { PATH: tools },
          onProgress: phase => phases.push(phase),
        }),
      ).rejects.toThrow('requires squashfuse, fusermount, and mksquashfs');
      expect(phases).toEqual(['enumerating_dependencies', 'cache_miss']);
      expect(temporary).not.toHaveBeenCalled();
    },
  );

  it('reuses a cache key across root package names while binding compiler options and dependency pins', async () => {
    const cacheRoot = path.join(directory, 'cache');
    fs.unlinkSync(path.join(tools, 'mksquashfs'));
    const prepare = () => prepareMathProofEnvironment(project, packages, { cacheRoot, env: { PATH: tools } });
    const configure = (name: string, revision: string, option = 'false') => {
      fs.writeFileSync(
        path.join(project, 'lakefile.toml'),
        `name = "${name}"\n[leanOptions]\nautoImplicit = ${option}\n`,
      );
      fs.writeFileSync(
        path.join(project, 'lake-manifest.json'),
        JSON.stringify({ name, packages: [{ name: 'dependency', rev: revision }] }),
      );
    };
    configure('first-problem', 'revision-a');
    await expect(prepare()).rejects.toThrow('requires squashfuse');
    const keys = () =>
      fs
        .readdirSync(cacheRoot)
        .filter(file => file.endsWith('.lock'))
        .sort();
    const first = keys();
    configure('second-problem', 'revision-a');
    await expect(prepare()).rejects.toThrow('requires squashfuse');
    expect(keys()).toEqual(first);
    configure('second-problem', 'revision-b');
    await expect(prepare()).rejects.toThrow('requires squashfuse');
    expect(keys()).toHaveLength(2);
    configure('second-problem', 'revision-a', 'true');
    await expect(prepare()).rejects.toThrow('requires squashfuse');
    expect(keys()).toHaveLength(3);
  });

  it('waits for the process building the same image and allows cancellation without copying', async () => {
    const cacheRoot = path.join(directory, 'cache');
    fs.unlinkSync(path.join(tools, 'mksquashfs'));
    await expect(prepareMathProofEnvironment(project, packages, { cacheRoot, env: { PATH: tools } })).rejects.toThrow();
    const lockPath = path.join(
      cacheRoot,
      fs.readdirSync(cacheRoot).find(file => file.endsWith('.lock'))!,
    );
    const temporary = vi.spyOn(fs, 'mkdtempSync');
    await withMathRuntimeLease({ lockPath, flockExecutable: '/usr/bin/flock' }, async () => {
      const controller = new AbortController();
      const phases: string[] = [];
      await expect(
        prepareMathProofEnvironment(project, packages, {
          cacheRoot,
          env: { PATH: tools },
          signal: controller.signal,
          onProgress: phase => {
            phases.push(phase);
            if (phase === 'waiting_for_cached_image') controller.abort();
          },
        }),
      ).rejects.toThrow();
      expect(phases).toContain('waiting_for_cached_image');
      expect(temporary).not.toHaveBeenCalled();
    });
  });

  it('requires the compressor for a new image but allows mounting cached images without it', () => {
    fs.unlinkSync(path.join(tools, 'mksquashfs'));
    for (const mode of ['mount', 'build']) {
      const probe = spawnSync('/usr/bin/python3', ['-c', MATH_SEALED_ENVIRONMENT_HELPER, '--check-tools', mode], {
        env: { PATH: tools },
        encoding: 'utf8',
        timeout: 5000,
        maxBuffer: 4096,
      });
      expect(probe.status).toBe(mode === 'mount' ? 0 : 1);
      expect(JSON.parse(probe.stdout).state).toBe(mode === 'mount' ? 'ready' : 'blocked');
    }
  });

  it('accepts snapfuse and fusermount3 without invoking any of the tools', () => {
    fs.renameSync(path.join(tools, 'squashfuse'), path.join(tools, 'snapfuse'));
    fs.renameSync(path.join(tools, 'fusermount'), path.join(tools, 'fusermount3'));
    const probe = spawnSync('/usr/bin/python3', ['-c', MATH_SEALED_ENVIRONMENT_HELPER, '--check-tools', 'build'], {
      env: { PATH: tools },
      encoding: 'utf8',
      timeout: 5000,
      maxBuffer: 4096,
    });
    expect(probe.status).toBe(0);
    expect(JSON.parse(probe.stdout)).toEqual({ state: 'ready' });
  });
});

it.skipIf(process.env.DEEPSCIENTIST_TEST_FUSE !== '1')(
  'rejects source changes after copying without publishing a cached image',
  async () => {
    const root = fs.realpathSync(fs.mkdtempSync(path.join('/var/tmp', 'proof-environment-source-change-')));
    const project = path.join(root, 'project'),
      packages = path.join(root, 'packages');
    const cacheRoot = path.join(root, 'cache'),
      source = path.join(packages, 'Public.lean');
    let changed = false;
    let prepared: Awaited<ReturnType<typeof prepareMathProofEnvironment>> | undefined;
    try {
      fs.mkdirSync(project);
      fs.mkdirSync(packages);
      fs.writeFileSync(source, 'theorem helper : True := by trivial\n');
      const preparation = prepareMathProofEnvironment(project, packages, {
        cacheRoot,
        env: { PATH: `${process.env.PATH ?? '/usr/bin:/bin'}:/usr/sbin` },
        deadlineAt: Date.now() + 20_000,
        onProgress: phase => {
          if (phase === 'building_image' && !changed) {
            fs.appendFileSync(source, '-- changed after the snapshot was copied\n');
            changed = true;
          }
        },
      }).then(proof => {
        prepared = proof;
        return proof;
      });
      await expect(preparation).rejects.toThrow('Proof environment dependency changed during preparation.');
      expect(changed).toBe(true);
      expect(fs.readdirSync(cacheRoot).filter(file => file.endsWith('.json') || file.endsWith('.squashfs'))).toEqual(
        [],
      );
    } finally {
      await prepared?.dispose();
      fs.rmSync(root, { recursive: true, force: true });
    }
  },
  25_000,
);

it.skipIf(process.env.DEEPSCIENTIST_TEST_FUSE !== '1')(
  'builds one real immutable image for concurrent projects and retains independent project bindings',
  async () => {
    const root = fs.realpathSync(fs.mkdtempSync(path.join('/var/tmp', 'proof-environment-sharing-')));
    const packages = path.join(root, 'packages'),
      cacheRoot = path.join(root, 'cache');
    const projects = ['first', 'second'].map(name => path.join(root, name));
    const prepared: Awaited<ReturnType<typeof prepareMathProofEnvironment>>[] = [];
    try {
      fs.mkdirSync(packages);
      fs.writeFileSync(path.join(packages, 'Public.lean'), 'theorem helper : True := by trivial\n');
      fs.writeFileSync(path.join(packages, 'Solution.lean'), 'excluded reference fixture\n');
      for (const project of projects) {
        fs.mkdirSync(project);
        fs.writeFileSync(path.join(project, 'lean-toolchain'), 'leanprover/lean4:v4.35.0-rc3\n');
        fs.writeFileSync(path.join(project, 'lakefile.toml'), `name = "${path.basename(project)}"\n`);
        fs.writeFileSync(
          path.join(project, 'lake-manifest.json'),
          JSON.stringify({ name: path.basename(project), packages: [] }),
        );
      }
      const phases: string[][] = [[], []];
      const outcomes = await Promise.allSettled(
        projects.map(async (project, index) => {
          const proof = await prepareMathProofEnvironment(project, packages, {
            cacheRoot,
            env: { PATH: `${process.env.PATH ?? '/usr/bin:/bin'}:/usr/sbin` },
            deadlineAt: Date.now() + 20_000,
            onProgress: phase => phases[index].push(phase),
          });
          prepared.push(proof);
          return proof;
        }),
      );
      for (const outcome of outcomes) if (outcome.status === 'rejected') throw outcome.reason;
      const proofs = outcomes.map(outcome => (outcome as PromiseFulfilledResult<(typeof prepared)[number]>).value);
      expect(fs.readdirSync(cacheRoot).filter(file => file.endsWith('.squashfs'))).toHaveLength(1);
      expect(phases.filter(items => items.includes('building_image'))).toHaveLength(1);
      expect(phases.filter(items => items.includes('cache_hit'))).toHaveLength(1);
      const environments = projects.map((project, index) =>
        resolveMathProofEnvironment(project, { [MATH_PROOF_ENVIRONMENT_ENV]: proofs[index].environmentValue })!,
      );
      expect(environments[0].identity).toBe(environments[1].identity);
      expect(environments[0].packagesRoot).not.toBe(environments[1].packagesRoot);
      for (const environment of environments) {
        expect(fs.readFileSync(path.join(environment.packagesRoot, 'Public.lean'), 'utf8')).toContain('by trivial');
        expect(fs.existsSync(path.join(environment.packagesRoot, 'Solution.lean'))).toBe(false);
      }
      fs.appendFileSync(path.join(projects[1], 'lakefile.toml'), '[leanOptions]\nautoImplicit = false\n');
      expect(() => environments[1].verify()).toThrow('does not match the project configuration');
      expect(() => environments[0].verify()).not.toThrow();
    } finally {
      await Promise.all(prepared.map(proof => proof.dispose()));
      fs.rmSync(root, { recursive: true, force: true });
    }
  },
  25_000,
);

const toml = (value: unknown): string =>
  value && typeof value === 'object'
    ? `{${Object.entries(value)
        .map(([key, entry]) => `${JSON.stringify(key)}=${toml(entry)}`)
        .join(',')}}`
    : JSON.stringify(value);
/**
 * `codex sandbox` arguments for the same named profile a worker thread starts with. `readable` are the extra
 * roots a worker is given to read, as research tools are; the home allowlist masks everything else in the home.
 */
const workerSandbox = (workspace: string, readable: readonly string[] = []) => [
  'sandbox',
  '--permission-profile',
  MATH_WORKER_PERMISSION_PROFILE,
  ...Object.entries(
    mathWorkerPermissionConfig(
      workspace,
      [],
      hostPrivateRoots([workspace], harnessReadRoots(process.env, [workspace], undefined, readable)),
    ),
  ).flatMap(([key, value]) => ['-c', `${key}=${toml(value)}`]),
  '-C',
  workspace,
  '--',
];

// Opt in on hosts with Codex, FUSE, squashfs tools and the pinned Lean toolchain.
it.skipIf(process.env.DEEPSCIENTIST_TEST_CODEX_SANDBOX !== '1')(
  'compiles saved Lean through a real Codex PID namespace using the same sealed dependencies',
  async () => {
    const directory = fs.realpathSync(fs.mkdtempSync(path.join('/var/tmp', 'proof-environment-codex-')));
    const project = path.join(directory, 'project'),
      packages = path.join(directory, 'packages');
    const profile = path.join(directory, 'codex-profile');
    for (const root of [project, packages, profile, path.join(project, '.lake')])
      fs.mkdirSync(root, { recursive: true });
    fs.writeFileSync(path.join(project, 'lean-toolchain'), 'leanprover/lean4:v4.31.0\n');
    fs.writeFileSync(path.join(project, 'Probe.lean'), 'example : True := by trivial\n');
    fs.writeFileSync(path.join(packages, 'Dependency.lean'), 'example : True := by trivial\n');
    const environmentFile = path.join(project, '.lake', 'environment.json');
    let proof: Awaited<ReturnType<typeof prepareMathProofEnvironment>> | undefined;
    try {
      const env = { ...process.env, DEEPSCIENTIST_MATH_ENV_FILE: environmentFile };
      proof = await prepareMathProofEnvironment(project, packages, { env, deadlineAt: Date.now() + 15_000 });
      const host = { ...env, [MATH_PROOF_ENVIRONMENT_ENV]: proof.environmentValue };
      fs.writeFileSync(environmentFile, JSON.stringify(projectMathematicsRuntimeEnvironment(host)));
      const worker = mathProofEnvironmentWorkerEnvironment(project, host);
      expect(worker[MATH_PROOF_ENVIRONMENT_ENV]).toBe(host[MATH_PROOF_ENVIRONMENT_ENV]);
      expect(JSON.parse(worker[MATH_PROOF_ENVIRONMENT_SANDBOX_ENV]!).rootPath).not.toMatch(/^\/proc\//u);
      // The worker's own profile: the lease handshake must pass the managed proxy that closes TCP.
      const command = [
        // The built checker is a tool the worker is given, like the research tools a real thread reads.
        ...workerSandbox(project, [path.resolve('out/main')]),
        process.execPath,
        path.resolve('out/main/agent-tools/math.mjs'),
        'check-lean',
        '--workspace',
        project,
        '--file',
        'Probe.lean',
        '--timeout-seconds',
        '15',
      ];
      const check = (environment: NodeJS.ProcessEnv) =>
        spawnSync('codex', command, {
          env: { ...environment, CODEX_HOME: profile },
          encoding: 'utf8',
          timeout: 20_000,
          maxBuffer: 8192,
        });
      const before = check(host);
      expect(before.status, before.stderr).toBe(1);
      // The checker reports the unbound host environment as a structured infrastructure error on stdout.
      expect(JSON.parse(before.stdout)).toMatchObject({
        status: 'infrastructure-error',
        error: {
          code: 'math_lean_proof_environment_unavailable',
          message: expect.stringMatching(/ENOENT.*\/proc\/\d+\/stat/u),
        },
      });
      const after = check(worker);
      expect(after.error).toBeUndefined();
      expect(after.status, after.stderr).toBe(0);
      expect(JSON.parse(after.stdout)).toMatchObject({
        exitCode: 0,
        timedOut: false,
        phases: [{ file: 'Probe.lean', cached: false, exitCode: 0 }],
      });
      expect(fs.readFileSync(path.join(packages, 'Dependency.lean'), 'utf8')).toBe('example : True := by trivial\n');
    } finally {
      await proof?.dispose();
      fs.rmSync(directory, { recursive: true, force: true });
    }
  },
  45_000,
);

it.skipIf(process.env.DEEPSCIENTIST_TEST_CODEX_SANDBOX !== '1')(
  'lets a worker reach a workspace socket but no host TCP port or socket under /tmp',
  async () => {
    const workspace = fs.realpathSync(fs.mkdtempSync(path.join('/var/tmp', 'worker-network-')));
    const hiddenRoot = fs.mkdtempSync('/tmp/worker-network-hidden-');
    const listeners: net.Server[] = [];
    const listen = (target: string | number) =>
      new Promise<void>((resolve, reject) => {
        const server = net.createServer(socket => socket.end('ok')).once('error', reject);
        listeners.push(server);
        typeof target === 'number' ? server.listen(target, '127.0.0.1', resolve) : server.listen(target, resolve);
      });
    try {
      const lease = path.join(workspace, 'lease.sock'),
        hidden = path.join(hiddenRoot, 'service.sock');
      await listen(lease);
      await listen(hidden);
      await listen(0);
      const port = (listeners[2]!.address() as net.AddressInfo).port;
      const probe = `const net = require('node:net');
const reach = target => new Promise(resolve => {
  const socket = net.connect(target); socket.setTimeout(3000, () => { socket.destroy(); resolve('timeout'); });
  socket.once('data', () => { socket.destroy(); resolve('reached'); }).once('error', error => resolve(error.code));
});
Promise.all([reach(${JSON.stringify(lease)}), reach(${JSON.stringify(hidden)}), reach({ host: '127.0.0.1', port: ${port} })])
  .then(([lease, hidden, tcp]) => console.log(JSON.stringify({ lease, hidden, tcp })));`;
      const result = await new Promise<{ status: number | null; stdout: string; stderr: string }>(resolve => {
        execFile(
          'codex',
          [...workerSandbox(workspace), process.execPath, '-e', probe],
          { env: { ...process.env, CODEX_HOME: workspace }, timeout: 20_000 },
          (error, stdout, stderr) => resolve({ status: error ? Number(error.code ?? 1) : 0, stdout, stderr }),
        );
      });
      expect(result.status, result.stderr).toBe(0);
      const reached = JSON.parse(result.stdout);
      expect(reached.lease).toBe('reached');
      expect(reached.hidden).not.toBe('reached');
      expect(reached.tcp).not.toBe('reached');
    } finally {
      for (const server of listeners) server.close();
      fs.rmSync(hiddenRoot, { recursive: true, force: true });
      fs.rmSync(workspace, { recursive: true, force: true });
    }
  },
  30_000,
);
