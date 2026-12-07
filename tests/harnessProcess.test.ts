import fs from 'node:fs';
import net from 'node:net';
import path from 'node:path';
import { spawn, spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { outermostMathPaths } from '../src/math/paths';
import {
  confirmHarnessProcessStopped,
  HARNESS_READ_ROOTS_ENV,
  harnessReadRoots,
  hostCredentialRoots,
  hostPrivateRoots,
  prepareHarnessProcess,
  type HarnessProcessIdentity,
} from '../src/runtime/harnessProcess';

const hasBwrap = process.platform === 'linux' && fs.existsSync('/usr/bin/bwrap');

function processIdentity(pid: number): HarnessProcessIdentity {
  const stat = fs.readFileSync(`/proc/${pid}/stat`, 'utf8');
  return {
    schema: 'theorem-os.harness-process-identity.v1',
    pid,
    startTime: stat
      .slice(stat.lastIndexOf(')') + 2)
      .trim()
      .split(/\s+/u)[19]!,
    bootId: fs.readFileSync('/proc/sys/kernel/random/boot_id', 'utf8').trim(),
    pidNamespace: fs.readlinkSync(`/proc/${pid}/ns/pid`),
  };
}

it('preserves the order and spelling of distinct outermost permission roots', () => {
  const absoluteRoot = path.parse(process.cwd()).root;
  const first = path.join(absoluteRoot, 'private');
  const sibling = first + '-other';
  const nested = path.join(first, 'tools');
  expect(outermostMathPaths([nested, sibling, first, sibling])).toEqual([sibling, first]);
  expect(outermostMathPaths([first + path.sep, sibling, nested])).toEqual([first + path.sep, sibling]);
  expect(outermostMathPaths([first, first + path.sep, nested, sibling])).toEqual([sibling]);
  expect(outermostMathPaths([nested, absoluteRoot, sibling])).toEqual([absoluteRoot]);
  if (path.sep === '/') expect(outermostMathPaths([first.toUpperCase(), first])).toEqual([first.toUpperCase(), first]);
});

describe('shared native harness process isolation', () => {
  let root: string, workspace: string, profile: string, outside: string;
  beforeEach(() => {
    root = fs.realpathSync(
      fs.mkdtempSync(path.join(process.env.TMPDIR || '/data/lzh/default-storage/tmp', 'harness-isolation-')),
    );
    [workspace, profile, outside] = ['work', 'profile', 'outside'].map(name => path.join(root, name));
    for (const directory of [workspace, profile, outside]) fs.mkdirSync(directory);
  });
  afterEach(() => {
    vi.restoreAllMocks();
    fs.rmSync(root, { recursive: true, force: true });
  });
  function run(code: string, hiddenRoots: string[] = [], environment: NodeJS.ProcessEnv = process.env) {
    const launch = prepareHarnessProcess({ workspace, profile, hiddenRoots, environment }, process.execPath, [
      '-e',
      code,
    ]);
    return {
      ...spawnSync(launch.command, launch.args, { env: launch.env, encoding: 'utf8', timeout: 10_000 }),
      launch,
    };
  }

  it('permits work, profile and temp writes while denying unrelated host writes', () => {
    const result = run(`const fs=require('fs');
      fs.writeFileSync(${JSON.stringify(path.join(workspace, 'proof.lean'))}, 'draft');
      fs.writeFileSync(${JSON.stringify(path.join(profile, 'session'))}, 'saved');
      fs.writeFileSync(process.env.TMPDIR+'/temporary', 'ok');
      try { fs.writeFileSync(${JSON.stringify(path.join(outside, 'escape'))}, 'bad'); process.exit(9); }
      catch (e) { if (e.code !== 'EROFS' && e.code !== 'EACCES') throw e; }`);
    expect(result.stderr).toBe('');
    expect(result.status).toBe(0);
    expect(fs.readFileSync(path.join(workspace, 'proof.lean'), 'utf8')).toBe('draft');
    expect(fs.existsSync(path.join(outside, 'escape'))).toBe(false);
    expect(result.launch.isolationReceipt).toMatchObject({ backend: 'bwrap', pidNamespace: true });
  });

  it('masks sibling sockets under /tmp and preserves the workspace, profile, lock and tool paths', async () => {
    const temporary = fs.mkdtempSync('/tmp/harness-sockets-');
    const server = net.createServer();
    try {
      const work = path.join(temporary, 'work'),
        profile = path.join(temporary, 'profile'),
        tools = path.join(temporary, 'tools'),
        lock = path.join(temporary, 'lean.lock'),
        socket = path.join(temporary, 'host.sock');
      for (const directory of [work, profile, tools]) fs.mkdirSync(directory);
      fs.writeFileSync(lock, '');
      fs.writeFileSync(path.join(tools, 'input'), 'pinned tool input');
      await new Promise<void>(resolve => server.listen(socket, resolve));
      const launch = prepareHarnessProcess(
        {
          workspace: work,
          profile,
          readableRoots: [tools],
          environment: { PATH: '/usr/bin:/bin', DEEPSCIENTIST_MATH_LEAN_LOCK: lock },
        },
        process.execPath,
        [
          '-e',
          `const fs = require('fs');
          if (fs.lstatSync(${JSON.stringify(socket)}).isSocket()) process.exit(9);
          if (fs.readFileSync(${JSON.stringify(path.join(tools, 'input'))}, 'utf8') !== 'pinned tool input')
            process.exit(8);
          for (const dir of [process.cwd(), process.env.TMPDIR, ${JSON.stringify(profile)}])
            fs.writeFileSync(dir + '/ready', '');
          fs.appendFileSync(${JSON.stringify(lock)}, 'locked');`,
        ],
      );
      const result = spawnSync(launch.command, launch.args, { env: launch.env, encoding: 'utf8', timeout: 10_000 });
      expect(result.status, result.stderr).toBe(0);
      expect(launch.isolationReceipt.hiddenRoots).toContain(socket);
      expect(fs.readFileSync(lock, 'utf8')).toBe('locked');
    } finally {
      await new Promise<void>(resolve => server.close(() => resolve()));
      fs.rmSync(temporary, { recursive: true, force: true });
    }
  });

  it('masks directory and file contents from arbitrary shell children', () => {
    const secret = path.join(outside, 'secret'),
      directory = path.join(outside, 'private');
    fs.mkdirSync(directory);
    fs.writeFileSync(secret, 'hidden file');
    fs.writeFileSync(path.join(directory, 'canary'), 'hidden directory');
    const result = run(
      `const fs=require('fs'), cp=require('child_process');
      try { if(fs.readFileSync(${JSON.stringify(secret)},'utf8')!=='') process.exit(7); }
      catch(e) { if(e.code!=='EACCES' && e.code!=='EPERM') throw e; }
      if(fs.readdirSync(${JSON.stringify(directory)}).length!==0) process.exit(8);
      const child=cp.spawnSync('/bin/cat',[${JSON.stringify(path.join(directory, 'canary'))}]);
      if(child.status===0) process.exit(9);`,
      [secret, directory],
    );
    expect(result.status, result.stderr).toBe(0);
    expect(fs.readFileSync(secret, 'utf8')).toBe('hidden file');
  });

  it('keeps masks inside the workspace and profile after rebinding their parents', () => {
    const hiddenDirectory = path.join(workspace, '.scratch', 'private');
    const hiddenFile = path.join(profile, 'auth.json');
    fs.mkdirSync(hiddenDirectory, { recursive: true });
    fs.writeFileSync(path.join(hiddenDirectory, 'canary'), 'private');
    fs.writeFileSync(hiddenFile, 'private');
    const launch = prepareHarnessProcess(
      { workspace, profile, readOnlyWorkspace: true, hiddenRoots: [hiddenDirectory, hiddenFile] },
      process.execPath,
      [
        '-e',
        `const fs = require('node:fs');
         if (fs.readdirSync(${JSON.stringify(hiddenDirectory)}).length) process.exit(7);
         try { if (fs.readFileSync(${JSON.stringify(hiddenFile)}, 'utf8')) process.exit(8); }
         catch (error) { if (!['EACCES', 'EPERM'].includes(error.code)) throw error; }
         fs.writeFileSync(process.env.TMPDIR + '/draft', 'own scratch');`,
      ],
    );
    const result = spawnSync(launch.command, launch.args, { env: launch.env, encoding: 'utf8', timeout: 10_000 });
    expect(result.status, result.stderr).toBe(0);
    expect(launch.isolationReceipt.hiddenRoots).toEqual(expect.arrayContaining([hiddenDirectory, hiddenFile]));
    expect(fs.readFileSync(hiddenFile, 'utf8')).toBe('private');
  });

  it('masks hosted run state across library rounds while mounting only the current writer inputs', async () => {
    const runRoot = path.join(outside, 'run');
    const runtime = path.join(runRoot, 'rounds', '1', 'result.json.runtime');
    const workspace = path.join(runtime, 'team-workspaces', 'own');
    const profile = path.join(runRoot, 'codex', 'runtime');
    const projection = path.join(runtime, 'environment-team-own.json');
    const models = path.join(runRoot, 'codex', 'models.json');
    const lock = path.join(runtime, 'lean.lock');
    const hidden = [
      path.join(runRoot, 'math.env'),
      path.join(runRoot, 'result.json'),
      path.join(runRoot, 'result.json.runtime', 'worktree', 'proof.lean'),
      path.join(runRoot, 'codex', 'config.toml'),
      path.join(runtime, 'state.json'),
      path.join(runtime, 'environment-team-peer.json'),
      path.join(runtime, 'team-workspaces', 'peer', 'proof.lean'),
      path.join(outside, 'active-run.json'),
      path.join(outside, 'build.json'),
    ];
    for (const file of [...hidden, projection, models, lock]) {
      fs.mkdirSync(path.dirname(file), { recursive: true });
      fs.writeFileSync(file, file === lock ? '' : 'fixture');
    }
    for (const directory of [workspace, profile]) fs.mkdirSync(directory, { recursive: true });
    const late = path.join(runtime, 'late-checkpoint.json');
    const ready = path.join(workspace, 'ready');
    const go = path.join(workspace, 'go');
    const launch = prepareHarnessProcess(
      {
        workspace,
        profile,
        privateRunRoot: runRoot,
        privateRunReadFiles: [projection, models],
        isolatedWorkspaceParent: path.dirname(workspace),
        hiddenRoots: hidden.slice(-2),
        environment: { ...process.env, DEEPSCIENTIST_MATH_LEAN_LOCK: lock },
      },
      process.execPath,
      [
        '-e',
        `const fs = require('node:fs');
        fs.writeFileSync(${JSON.stringify(ready)}, 'ready');
        const timer = setInterval(() => {
          if (!fs.existsSync(${JSON.stringify(go)})) return;
          clearInterval(timer);
          for (const file of ${JSON.stringify([...hidden, late])}) {
            try { if (fs.readFileSync(file, 'utf8')) process.exit(7); }
            catch (error) { if (!['ENOENT', 'EACCES', 'EPERM'].includes(error.code)) throw error; }
          }
          for (const file of ${JSON.stringify([projection, models])}) {
            if (fs.readFileSync(file, 'utf8') !== 'fixture') process.exit(8);
            try { fs.appendFileSync(file, 'bad'); process.exit(9); }
            catch (error) { if (!['EROFS', 'EACCES'].includes(error.code)) throw error; }
          }
          fs.appendFileSync(${JSON.stringify(lock)}, 'locked');
          fs.writeFileSync(${JSON.stringify(path.join(profile, 'session'))}, 'saved');
        }, 10);`,
      ],
    );
    const child = spawn(launch.command, launch.args, { env: launch.env, stdio: ['ignore', 'ignore', 'pipe'] });
    let stderr = '';
    child.stderr.on('data', chunk => {
      stderr += String(chunk);
    });
    const exited = new Promise<number | null>(resolve => child.once('close', resolve));
    try {
      await vi.waitFor(() => expect(fs.existsSync(ready), stderr).toBe(true));
      fs.writeFileSync(late, 'private');
      fs.writeFileSync(go, 'go');
      expect(await exited, stderr).toBe(0);
      expect(fs.readFileSync(lock, 'utf8')).toBe('locked');
      expect(fs.readFileSync(path.join(profile, 'session'), 'utf8')).toBe('saved');
      expect(launch.isolationReceipt).toMatchObject({
        hiddenRoots: expect.arrayContaining([runRoot, ...hidden.slice(-2)]),
        privateRun: { root: runRoot, workspace, profile, readOnlyFiles: [projection, models], writableLeanLock: lock },
      });
    } finally {
      child.kill('SIGKILL');
      await exited;
    }
  });

  it('lists credential stores at their real paths and keeps launch paths and toolchains visible', () => {
    const home = path.join(root, 'home'),
      linked = path.join(outside, 'linked-store');
    for (const directory of ['.config/app', '.config/work', '.codex/packages', '.ssh', '.elan'])
      fs.mkdirSync(path.join(home, directory), { recursive: true });
    fs.mkdirSync(linked);
    fs.symlinkSync(linked, path.join(home, '.config/linked'));
    fs.writeFileSync(path.join(home, '.codex/auth.json'), '{}');
    expect(hostCredentialRoots([workspace], [home])).toEqual(
      [path.join(home, '.codex/auth.json'), path.join(home, '.config'), path.join(home, '.ssh'), linked].sort(),
    );
    // A store holding the workspace is masked around it; one inside the workspace is not masked.
    expect(hostCredentialRoots([path.join(home, '.config/work')], [home])).toEqual(
      [path.join(home, '.codex/auth.json'), path.join(home, '.config/app'), path.join(home, '.ssh'), linked].sort(),
    );
    expect(hostCredentialRoots([home], [home])).toEqual([]);
    expect(hostCredentialRoots([], ['/', '', 'relative'])).toEqual([]);
  });

  it.skipIf(!hasBwrap)('binds only the requested read-only file from a home credential store', () => {
    const home = path.join(root, 'home');
    const store = path.join(home, '.config', 'provider');
    const catalog = path.join(store, 'models.json');
    const secret = path.join(store, 'token');
    fs.mkdirSync(store, { recursive: true });
    fs.writeFileSync(catalog, 'fixture catalog');
    fs.writeFileSync(secret, 'fixture secret');
    const workspaceFile = path.join(workspace, 'proof.lean');
    fs.writeFileSync(workspaceFile, 'proof');
    vi.stubEnv('HOME', home);
    try {
      const launch = prepareHarnessProcess(
        { workspace, profile, readOnlyFiles: [catalog, workspaceFile, catalog] },
        process.execPath,
        [
          '-e',
          `const fs = require('node:fs');
          const catalog = ${JSON.stringify(catalog)};
          if (fs.readFileSync(catalog, 'utf8') !== 'fixture catalog') process.exit(7);
          try { fs.appendFileSync(catalog, 'bad'); process.exit(8); }
          catch (error) { if (error.code !== 'EROFS') throw error; }
          try { if (fs.readFileSync(${JSON.stringify(secret)}, 'utf8')) process.exit(9); }
          catch (error) { if (!['ENOENT', 'EACCES', 'EPERM'].includes(error.code)) throw error; }
          fs.appendFileSync(${JSON.stringify(workspaceFile)}, ' draft');`,
        ],
      );
      const result = spawnSync(launch.command, launch.args, { env: launch.env, encoding: 'utf8', timeout: 10_000 });
      expect(result.status, result.stderr).toBe(0);
      expect(launch.isolationReceipt.readOnlyFiles).toEqual([catalog]);
      expect(fs.readFileSync(workspaceFile, 'utf8')).toBe('proof draft');
    } finally {
      vi.unstubAllEnvs();
    }
  });

  it.skipIf(!hasBwrap)('rejects invalid read-only files and conflicts with explicitly hidden roots', () => {
    const file = path.join(outside, 'models.json');
    const symlink = path.join(outside, 'link.json');
    fs.writeFileSync(file, '{}');
    fs.symlinkSync(file, symlink);
    for (const invalid of [outside, path.join(outside, 'missing.json'), symlink]) {
      expect(() => prepareHarnessProcess({ workspace, profile, readOnlyFiles: [invalid] }, '/bin/true', [])).toThrow(
        'math_harness_read_only_file_invalid',
      );
    }
    expect(() =>
      prepareHarnessProcess({ workspace, profile, readOnlyFiles: [file], hiddenRoots: [outside] }, '/bin/true', []),
    ).toThrow('math_harness_hidden_root_conflict');
  });

  it('hides unlisted home files from shell children while its PATH, toolchain and launch roots stay readable', () => {
    const home = path.join(root, 'home'),
      linked = path.join(outside, 'linked-store'),
      app = path.join(home, 'app');
    // An app worktree outside the home links its dependencies from a checkout inside it.
    const worktree = path.join(outside, 'worktree');
    for (const directory of [
      '.config/app',
      '.codex/packages',
      '.ssh',
      '.elan/bin',
      '.local/bin',
      'services/relay',
      'app',
      'checkout/node_modules/dep',
    ])
      fs.mkdirSync(path.join(home, directory), { recursive: true });
    fs.mkdirSync(worktree);
    fs.symlinkSync(path.join(home, 'checkout/node_modules'), path.join(worktree, 'node_modules'));
    fs.mkdirSync(linked);
    fs.writeFileSync(path.join(linked, 'token'), 'linked secret');
    fs.symlinkSync(linked, path.join(home, '.config/linked'));
    const secrets = {
      '.config/app/token': 'config secret',
      '.codex/auth.json': 'codex secret',
      '.codex/packages/tool': 'unlisted',
      '.ssh/id': 'ssh secret',
      'services/relay/credentials.txt': 'relay secret',
      'checkout/.env': 'checkout secret',
    };
    for (const [file, text] of Object.entries(secrets)) fs.writeFileSync(path.join(home, file), text);
    const visible = {
      '.elan/bin/lean': 'elan',
      '.local/bin/tool': 'path tool',
      'app/main.js': 'app',
      'checkout/node_modules/dep/index.js': 'dependency',
    };
    for (const [file, text] of Object.entries(visible)) fs.writeFileSync(path.join(home, file), text);
    vi.stubEnv('HOME', home);
    try {
      const environment = {
        ...process.env,
        PATH: `${path.join(home, '.local/bin')}:${process.env.PATH}`,
        ELAN_HOME: '',
      };
      const launch = prepareHarnessProcess(
        { workspace, profile, environment, readableRoots: [app, worktree] },
        process.execPath,
        [
          '-e',
          `const fs=require('fs'), cp=require('child_process');
        for (const file of ${JSON.stringify([...Object.keys(secrets).map(file => path.join(home, file)), path.join(linked, 'token')])}) {
          let text=''; try { text=fs.readFileSync(file,'utf8'); } catch(e) { if(e.code!=='ENOENT'&&e.code!=='EACCES') throw e; }
          if(text) process.exit(7);
          if(cp.spawnSync('/bin/cat',[file]).stdout.length) process.exit(8);
        }
        for (const [file, text] of ${JSON.stringify(Object.entries(visible).map(([file, text]) => [path.join(home, file), text]))})
          if(fs.readFileSync(file,'utf8')!==text) process.exit(9);
        if(fs.readFileSync(${JSON.stringify(path.join(worktree, 'node_modules/dep/index.js'))},'utf8')!=='dependency') process.exit(10);`,
        ],
      );
      const result = spawnSync(launch.command, launch.args, { env: launch.env, encoding: 'utf8', timeout: 10_000 });
      expect(result.status, result.stderr).toBe(0);
      expect(launch.isolationReceipt.hiddenRoots).toEqual(
        expect.arrayContaining([
          path.join(home, '.config'),
          path.join(home, '.codex'),
          path.join(home, 'services'),
          linked,
        ]),
      );
      expect(launch.isolationReceipt.homeReadRoots).toEqual(
        expect.arrayContaining([
          app,
          worktree,
          path.join(home, 'checkout/node_modules'),
          path.join(home, '.elan'),
          path.join(home, '.local/bin'),
        ]),
      );
    } finally {
      vi.unstubAllEnvs();
    }
    expect(fs.readFileSync(path.join(home, '.codex/auth.json'), 'utf8')).toBe('codex secret');
  });

  it('derives home read roots from the launch environment, executable and a verified workspace worktree', () => {
    const home = path.join(root, 'home'),
      bin = path.join(home, '.local/bin');
    const release = path.join(home, '.codex/packages/releases/1/bin'),
      current = path.join(home, '.codex/packages/current');
    const npm = path.join(home, '.npm-global/lib/node_modules'),
      cache = path.join(home, 'mathlib-cache');
    const gitdir = path.join(home, 'repo/.git/worktrees/work'),
      unlisted = path.join(home, 'unlisted');
    const shimDirectory = path.join(workspace, '.scratch', 'bin');
    for (const directory of [
      bin,
      release,
      path.join(npm, '@scope/cli'),
      path.join(root, 'opt/tool/bin'),
      cache,
      gitdir,
      unlisted,
      shimDirectory,
      path.join(workspace, '.lake/packages'),
    ])
      fs.mkdirSync(directory, { recursive: true });
    fs.writeFileSync(path.join(release, 'codex'), '');
    fs.writeFileSync(path.join(npm, '@scope/cli/cli.js'), '');
    fs.symlinkSync('releases/1', current);
    fs.symlinkSync(path.join(current, 'bin/codex'), path.join(bin, 'codex'));
    fs.symlinkSync(path.join(npm, '@scope/cli/cli.js'), path.join(bin, 'cli'));
    fs.symlinkSync(cache, path.join(workspace, '.lake/packages/mathlib'));
    fs.symlinkSync(unlisted, path.join(workspace, '.lake/packages/other'));
    const unlistedProgram = path.join(unlisted, 'program');
    fs.writeFileSync(unlistedProgram, '');
    fs.symlinkSync(unlistedProgram, path.join(shimDirectory, 'worker-link'));
    fs.writeFileSync(path.join(workspace, '.git'), `gitdir: ${gitdir}\n`);
    fs.writeFileSync(path.join(gitdir, 'commondir'), '../..\n');
    fs.writeFileSync(path.join(gitdir, 'gitdir'), path.join(workspace, '.git') + '\n');
    const roots = harnessReadRoots(
      {
        PATH: `${shimDirectory}:${bin}:${path.join(root, 'opt/tool/bin')}:/usr/bin`,
        LEAN_PATH: path.join(home, 'lean-path'),
        DEEPSCIENTIST_MATH_ENV_FILE: path.join(root, 'conf/math.env'),
        [HARNESS_READ_ROOTS_ENV]: `${path.join(home, 'granted')}:relative`,
        DEEPSCIENTIST_MATH_PROOF_ENVIRONMENT: JSON.stringify({
          rootPath: path.join(home, 'proof'),
          leaseSocket: path.join(home, 'lease.sock'),
        }),
        DEEPSCIENTIST_MATH_TOOLS_ROOT: path.join(root, 'tools/runtime'),
        DEEPSCIENTIST_MATH_TRUSTED_CACHE_ROOTS: cache,
      },
      [workspace],
      path.join(bin, 'codex'),
      [path.join(home, 'app')],
      [home],
    );
    expect(roots).toEqual(
      expect.arrayContaining([
        bin,
        shimDirectory,
        path.dirname(shimDirectory),
        path.join(bin, 'codex'),
        path.join(current, 'bin/codex'),
        release,
        path.join(home, '.codex/packages/releases/1'),
        npm,
        path.join(root, 'opt/tool/bin'),
        path.join(root, 'opt/tool'),
        path.join(home, 'lean-path'),
        path.join(root, 'conf'),
        path.join(home, 'granted'),
        path.join(home, 'proof'),
        path.join(home, 'lease.sock'),
        path.join(root, 'tools/runtime'),
        path.join(root, 'tools'),
        path.join(home, '.elan'),
        path.join(home, 'app'),
        cache,
        gitdir,
        path.join(home, 'repo/.git'),
      ]),
    );
    // Neither a home nor its `.local` counts as an installation prefix; a workspace link grants nothing.
    for (const personal of [home, path.join(home, '.local'), '/', 'relative', unlisted, unlistedProgram])
      expect(roots).not.toContain(personal);
    // A read root's top-level links are followed; deeper links are not scanned.
    const deps = path.join(home, 'deps'),
      deep = path.join(home, 'deep'),
      app = path.join(home, 'app');
    for (const directory of [deps, deep, path.join(app, 'sub')]) fs.mkdirSync(directory, { recursive: true });
    fs.symlinkSync(deps, path.join(app, 'node_modules'));
    fs.symlinkSync(deep, path.join(app, 'sub/deep'));
    fs.symlinkSync('sub', path.join(app, 'inner'));
    fs.symlinkSync(path.join(home, 'missing'), path.join(app, 'dangling'));
    expect(harnessReadRoots({ ELAN_HOME: path.join(root, 'elan') }, [], undefined, [app], [home])).toEqual(
      [path.join(root, 'elan'), app, deps].sort(),
    );
    expect(harnessReadRoots({ ELAN_HOME: path.join(root, 'elan') }, [], undefined, [], [home])).toEqual([
      path.join(root, 'elan'),
    ]);
    // A script launcher brings its interpreter.
    const node = path.join(home, '.local/node-v1/bin/node'),
      script = path.join(outside, 'native');
    fs.mkdirSync(path.dirname(node), { recursive: true });
    fs.writeFileSync(node, '');
    fs.writeFileSync(script, `#!${node}\n`, { mode: 0o700 });
    expect(harnessReadRoots({ ELAN_HOME: path.join(root, 'elan') }, [], script, [], [home])).toEqual(
      [path.join(root, 'elan'), node, script].sort(),
    );
  });

  it('never widens the home allowlist from links or a forged .git the harness wrote in its own directories', () => {
    const home = path.join(root, 'home'),
      runs = path.join(home, 'runs/other-problem'),
      repo = path.join(home, 'repo/.git');
    const real = path.join(repo, 'worktrees/real'),
      stranger = path.join(repo, 'worktrees/stranger');
    for (const directory of [runs, real, stranger, path.join(workspace, 'a/b')])
      fs.mkdirSync(directory, { recursive: true });
    fs.writeFileSync(path.join(runs, 'answer'), 'other answer');
    for (const gitdir of [real, stranger]) fs.writeFileSync(path.join(gitdir, 'commondir'), '../..\n');
    fs.writeFileSync(path.join(real, 'gitdir'), path.join(workspace, '.git') + '\n');
    fs.writeFileSync(path.join(stranger, 'gitdir'), path.join(outside, 'stranger/.git') + '\n');
    const granted = () =>
      harnessReadRoots({ ELAN_HOME: path.join(root, 'elan') }, [workspace, profile], undefined, [], [home]);
    // Links planted at any depth of the workspace or profile.
    fs.symlinkSync(home, path.join(workspace, 'h'));
    fs.symlinkSync(runs, path.join(workspace, 'a/b/x'));
    fs.symlinkSync(home, path.join(profile, 'h'));
    expect(granted()).toEqual([path.join(root, 'elan')]);
    // A `.git` file naming a directory that does not name this checkout back, or not a worktree's metadata.
    for (const target of [runs, stranger, path.join(home, 'repo')]) {
      fs.writeFileSync(path.join(workspace, '.git'), `gitdir: ${target}\n`);
      expect(granted()).toEqual([path.join(root, 'elan')]);
    }
    // A `.git` symlink is not a worktree marker either.
    fs.rmSync(path.join(workspace, '.git'));
    fs.symlinkSync(path.join(real, 'gitdir'), path.join(workspace, '.git'));
    expect(granted()).toEqual([path.join(root, 'elan')]);
    fs.rmSync(path.join(workspace, '.git'));
    fs.writeFileSync(path.join(workspace, '.git'), `gitdir: ${real}\n`);
    expect(granted()).toEqual([path.join(root, 'elan'), repo, real].sort());
    // The shell cannot read through any planted link.
    vi.stubEnv('HOME', home);
    try {
      const launch = prepareHarnessProcess(
        { workspace, profile, environment: { ...process.env, ELAN_HOME: path.join(root, 'elan') } },
        process.execPath,
        [
          '-e',
          `const fs=require('fs');
          for (const file of ${JSON.stringify([
            path.join(runs, 'answer'),
            path.join(workspace, 'h/runs/other-problem/answer'),
            path.join(workspace, 'a/b/x/answer'),
            path.join(profile, 'h/runs/other-problem/answer'),
          ])}) {
            let text=''; try { text=fs.readFileSync(file,'utf8'); } catch(e) { if(e.code!=='ENOENT'&&e.code!=='EACCES') throw e; }
            if(text) process.exit(7);
          }`,
        ],
      );
      const result = spawnSync(launch.command, launch.args, { env: launch.env, encoding: 'utf8', timeout: 10_000 });
      expect(result.status, result.stderr).toBe(0);
    } finally {
      vi.unstubAllEnvs();
    }
  });

  it('masks a home around its launch and read roots, following user-owned links only', () => {
    const home = path.join(root, 'home'),
      store = path.join(outside, 'store');
    for (const directory of ['work', 'tools/bin', 'notes', '.ssh', '.config/tool'])
      fs.mkdirSync(path.join(home, directory), { recursive: true });
    fs.writeFileSync(path.join(home, 'tools/secret.txt'), 'secret');
    fs.mkdirSync(store);
    fs.symlinkSync(store, path.join(home, 'link'));
    fs.symlinkSync('/usr/bin', path.join(home, 'system'));
    expect(
      hostPrivateRoots(
        [path.join(home, 'work')],
        [path.join(home, 'tools/bin'), path.join(home, '.config/tool')],
        [home],
      ),
    ).toEqual(
      [
        path.join(home, '.config'),
        path.join(home, '.ssh'),
        path.join(home, 'notes'),
        path.join(home, 'tools/secret.txt'),
        store,
      ].sort(),
    );
    expect(hostPrivateRoots([], [], [home])).toEqual([home, store].sort());
    // A launch that writes the whole home keeps it.
    expect(hostPrivateRoots([home], [], [home])).toEqual([]);
  });

  it('masks credential stores around a workspace that lives inside one', () => {
    const home = path.join(root, 'home');
    workspace = path.join(home, '.config/work');
    fs.mkdirSync(workspace, { recursive: true });
    fs.mkdirSync(path.join(home, '.config/app'));
    fs.writeFileSync(path.join(home, '.config/app/token'), 'config secret');
    vi.stubEnv('HOME', home);
    try {
      const result = run(`const fs=require('fs');
        fs.writeFileSync(${JSON.stringify(path.join(workspace, 'proof.lean'))}, 'draft');
        if(fs.readdirSync(${JSON.stringify(path.join(home, '.config/app'))}).length) process.exit(7);`);
      expect(result.status, result.stderr).toBe(0);
    } finally {
      vi.unstubAllEnvs();
    }
    expect(fs.readFileSync(path.join(workspace, 'proof.lean'), 'utf8')).toBe('draft');
  });

  it('allows planning notes while the proof workspace and repository metadata are read-only', () => {
    const proof = path.join(workspace, 'proof.lean');
    const gitDirectory = path.join(workspace, '.git');
    fs.writeFileSync(proof, 'theorem proposed : True := by sorry');
    fs.mkdirSync(gitDirectory);
    const launch = prepareHarnessProcess({ workspace, profile, readOnlyWorkspace: true }, process.execPath, [
      '-e',
      `
        const fs = require('fs'), path = require('path');
        for (const file of ['proof.lean', 'new.lean', '.git/HEAD']) {
          try { fs.writeFileSync(file, 'bad'); process.exit(9); }
          catch (error) { if (error.code !== 'EROFS' && error.code !== 'EACCES') throw error; }
        }
        fs.writeFileSync(path.join(path.dirname(process.env.TMPDIR), 'plan.md'), 'route notes');
      `,
    ]);
    const result = spawnSync(launch.command, launch.args, { env: launch.env, encoding: 'utf8', timeout: 10_000 });
    expect(result.status, result.stderr).toBe(0);
    expect(fs.readFileSync(proof, 'utf8')).toContain('sorry');
    expect(fs.readFileSync(path.join(workspace, '.scratch', 'plan.md'), 'utf8')).toBe('route notes');
  });

  it('lets a Mathlib writer start a nested sandbox without exposing its hidden roots', () => {
    const canary = path.join(outside, 'canary');
    fs.writeFileSync(canary, 'private');
    const moduleFile = fileURLToPath(new URL('../src/runtime/harnessProcess.ts', import.meta.url));
    const result = spawnSync(
      '/usr/bin/bwrap',
      [
        '--die-with-parent',
        '--unshare-user',
        '--uid',
        '0',
        '--gid',
        '0',
        '--cap-add',
        'CAP_SYS_ADMIN',
        '--cap-add',
        'CAP_SETFCAP',
        '--bind',
        '/',
        '/',
        '--dev-bind',
        '/dev',
        '/dev',
        '--proc',
        '/proc',
        '--',
        'bun',
        '-e',
        `
        import { spawnSync } from 'node:child_process';
        import { prepareHarnessProcess } from ${JSON.stringify(moduleFile)};
        const workspace = ${JSON.stringify(workspace)};
        const launch = prepareHarnessProcess({ workspace, profile: ${JSON.stringify(profile)}, hiddenRoots: [${JSON.stringify(outside)}] },
          '/usr/bin/bwrap', ['--die-with-parent', '--unshare-user', '--unshare-pid', '--unshare-ipc', '--unshare-net',
            '--ro-bind', '/', '/', '--proc', '/proc', '--dev', '/dev', '--cap-drop', 'ALL', '--bind', workspace, workspace,
            '--', '/bin/sh', '-ec', 'test ! -r "$1"; printf draft > proof.lean', 'nested', ${JSON.stringify(canary)}]);
        process.exit(spawnSync(launch.command, launch.args, { env: launch.env, stdio: 'inherit' }).status ?? 1);
      `,
      ],
      { encoding: 'utf8', timeout: 10_000 },
    );
    expect(result.status, result.stderr).toBe(0);
    expect(fs.readFileSync(path.join(workspace, 'proof.lean'), 'utf8')).toBe('draft');
  });

  it('masks a missing hidden path at its existing parent and rejects workspace overlap', () => {
    const missing = path.join(outside, 'future', 'cache');
    const result = run(`if(require('fs').readdirSync(${JSON.stringify(outside)}).length)process.exit(9);`, [missing]);
    expect(result.status, result.stderr).toBe(0);
    expect(result.launch.isolationReceipt.hiddenRoots).toEqual(expect.arrayContaining([outside]));
    expect(() => run('', [path.join(root, 'future')])).toThrow('math_harness_hidden_root_conflict');
    expect(() =>
      prepareHarnessProcess({ workspace, profile: path.join(workspace, 'profile') }, '/bin/true', []),
    ).toThrow();
  });

  it('exposes only the explicitly pinned Lean lock as writable outside the worktree', () => {
    const lock = path.join(outside, 'lean.lock');
    fs.writeFileSync(lock, '');
    const result = run(`require('fs').appendFileSync(${JSON.stringify(lock)}, 'locked');`, [], {
      ...process.env,
      DEEPSCIENTIST_MATH_LEAN_LOCK: lock,
    });
    expect(result.status, result.stderr).toBe(0);
    expect(fs.readFileSync(lock, 'utf8')).toBe('locked');
    expect(() => run('', [outside], { ...process.env, DEEPSCIENTIST_MATH_LEAN_LOCK: lock })).toThrow(
      'math_harness_lean_lock_invalid',
    );
  });

  it('hides existing and future peers while rebinding only the member workspace', async () => {
    const members = path.join(outside, 'members'),
      sibling = path.join(members, 'peer'),
      future = path.join(members, 'later');
    workspace = path.join(members, 'own');
    fs.mkdirSync(workspace, { recursive: true });
    fs.mkdirSync(sibling);
    fs.writeFileSync(path.join(sibling, 'proof.lean'), 'unpublished peer proof');
    fs.writeFileSync(path.join(workspace, 'proof.lean'), 'own draft');
    const ready = path.join(profile, 'ready'),
      go = path.join(profile, 'go');
    const launch = prepareHarnessProcess({ workspace, profile, isolatedWorkspaceParent: members }, process.execPath, [
      '-e',
      `
      const fs=require('fs');
      fs.writeFileSync(${JSON.stringify(ready)}, 'ready');
      const timer=setInterval(() => {
        if(!fs.existsSync(${JSON.stringify(go)}))return;
        clearInterval(timer);
        if(fs.readdirSync(${JSON.stringify(members)}).join()!=='own')process.exit(7);
        for(const peer of ${JSON.stringify([sibling, future])}) {
          try { fs.readFileSync(peer+'/proof.lean'); process.exit(8); }
          catch(e) { if(e.code!=='ENOENT' && e.code!=='EACCES')throw e; }
        }
        fs.appendFileSync(${JSON.stringify(path.join(workspace, 'proof.lean'))}, ' continued');
      }, 10);`,
    ]);
    const child = spawn(launch.command, launch.args, { env: launch.env, stdio: ['ignore', 'ignore', 'pipe'] });
    let stderr = '';
    child.stderr.on('data', chunk => {
      stderr += String(chunk);
    });
    const exited = new Promise<number | null>(resolve => child.once('close', resolve));
    try {
      await vi.waitFor(() => expect(fs.existsSync(ready), stderr).toBe(true));
      fs.mkdirSync(future);
      fs.writeFileSync(path.join(future, 'proof.lean'), 'new peer proof');
      fs.writeFileSync(go, 'go');
      expect(await exited, stderr).toBe(0);
      expect(fs.readFileSync(path.join(workspace, 'proof.lean'), 'utf8')).toBe('own draft continued');
      expect(launch.isolationReceipt.hiddenRoots).toContain(members);
      expect(() =>
        prepareHarnessProcess({ workspace, profile, isolatedWorkspaceParent: outside }, '/bin/true', []),
      ).toThrow('math_harness_workspace_parent_invalid');
    } finally {
      child.kill('SIGKILL');
      await exited;
    }
  });

  it('confirms an actual writer that exits between reading its status and namespace', async () => {
    // This supervisor reaps the writer independently of the observing host.
    const supervisor = spawn(
      '/bin/sh',
      ['-c', 'sleep 30 & task_writer=$!; printf "%s\\n" "$task_writer"; wait "$task_writer"'],
      { stdio: ['ignore', 'pipe', 'ignore'] },
    );
    const exited = new Promise<void>(resolve => supervisor.once('close', () => resolve()));
    const writerPid = Number(
      await new Promise<string>(resolve => supervisor.stdout.once('data', bytes => resolve(String(bytes).trim()))),
    );
    const identity = processIdentity(writerPid);
    const readlink = fs.readlinkSync.bind(fs);
    let stoppedInWindow = false;
    let killed: ReturnType<typeof spawnSync> | undefined;
    const spy = vi.spyOn(fs, 'readlinkSync').mockImplementation((...args) => {
      if (args[0] === `/proc/${writerPid}/ns/pid` && !stoppedInWindow) {
        stoppedInWindow = true;
        killed = spawnSync(
          process.execPath,
          [
            '-e',
            `
          const fs = require('node:fs'), pid = Number(process.argv[1]);
          process.kill(pid, 'SIGKILL');
          const deadline = Date.now() + 1000;
          for (;;) {
            try { fs.readlinkSync('/proc/' + pid + '/ns/pid'); }
            catch (error) {
              if (error.code === 'ENOENT' || error.code === 'ESRCH') break;
              // A dying process can briefly deny namespace access before its
              // supervisor reaps it. Keep waiting for disappearance.
              if (error.code !== 'EACCES') throw error;
            }
            if (Date.now() >= deadline) process.exit(1);
          }
        `,
            String(writerPid),
          ],
          { encoding: 'utf8', timeout: 3000 },
        );
      }
      return readlink(...args);
    });
    try {
      const result = confirmHarnessProcessStopped(identity);
      expect(killed?.status, String(killed?.stderr)).toBe(0);
      expect(result).toEqual({ status: 'stopped' });
      expect(stoppedInWindow).toBe(true);
    } finally {
      spy.mockRestore();
      try {
        process.kill(writerPid, 'SIGKILL');
      } catch {
        /* The disposable writer was already reaped. */
      }
      supervisor.kill('SIGKILL');
      await exited;
    }
  });

  it.each(['ENOENT', 'ESRCH'])('keeps a live process unconfirmed when its namespace returns %s', code => {
    const identity = processIdentity(process.pid);
    const readlink = fs.readlinkSync.bind(fs);
    vi.spyOn(fs, 'readlinkSync').mockImplementation((...args) => {
      if (args[0] === `/proc/${process.pid}/ns/pid`)
        throw Object.assign(new Error('temporarily unavailable namespace'), { code });
      return readlink(...args);
    });
    expect(confirmHarnessProcessStopped(identity)).toMatchObject({ status: 'unconfirmed' });
  });
});
