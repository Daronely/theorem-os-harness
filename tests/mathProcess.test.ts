import crypto from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { spawn, type ChildProcess } from 'node:child_process';
import { EventEmitter } from 'node:events';
import { PassThrough } from 'node:stream';
import {
  closeMathProcess,
  confirmMathProcessStopped,
  limitMathOutput,
  MATH_PROCESS_OUTPUT_LIMIT,
  runMathProcess,
  runLeanProcess,
  trackMathProcessSession,
  watchMathProcessNamespace,
} from '../src/math/mathProcess';

const roots: string[] = [];
afterEach(() => {
  for (const root of roots.splice(0)) fs.rmSync(root, { recursive: true, force: true });
});

describe('process lifecycle and bounded output', () => {
  it.skipIf(process.platform !== 'linux')(
    'serializes processes sharing a Lean lock and cancels a waiting check',
    async () => {
      const root = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'math-lean-lock-')));
      roots.push(root);
      const marker = path.join(root, 'events');
      const lockEvents: string[] = [];
      const env = { ...process.env, DEEPSCIENTIST_MATH_LEAN_LOCK: path.join(root, 'compile.lock') };
      const script = `const fs = require('node:fs'); fs.appendFileSync(${JSON.stringify(marker)}, 'start\\n');
      setTimeout(() => fs.appendFileSync(${JSON.stringify(marker)}, 'end\\n'), 300);`;
      const first = runLeanProcess(process.execPath, ['-e', script], { cwd: root, env, timeoutMs: 5000 });
      await expect.poll(() => fs.existsSync(marker)).toBe(true);
      const controller = new AbortController();
      const cancelled = runLeanProcess(process.execPath, ['-e', script], {
        cwd: root,
        env,
        timeoutMs: 5000,
        signal: controller.signal,
        onLockProgress: event => lockEvents.push(event),
      });
      controller.abort();
      const second = runLeanProcess(process.execPath, ['-e', script], { cwd: root, env, timeoutMs: 5000 });
      expect(await cancelled).toMatchObject({ aborted: true });
      expect(lockEvents).toEqual(['lean_lock_waiting']);
      for (const result of await Promise.all([first, second]))
        expect(result).toMatchObject({ exitCode: 0, timedOut: false });
      expect(fs.readFileSync(marker, 'utf8')).toBe('start\nend\nstart\nend\n');
    },
  );

  it.skipIf(process.platform !== 'linux')('preserves inherited descriptors through the Lean lock wrapper', async () => {
    const root = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'math-lean-fd-')));
    roots.push(root);
    const input = path.join(root, 'input');
    fs.writeFileSync(input, 'pinned input');
    const descriptor = fs.openSync(input, 'r');
    const lockEvents: string[] = [];
    try {
      const result = await runLeanProcess(
        process.execPath,
        ['-e', "process.stdout.write(require('node:fs').readFileSync(3, 'utf8'))"],
        {
          cwd: root,
          timeoutMs: 5000,
          inheritedFds: [descriptor],
          onLockProgress: event => lockEvents.push(event),
          env: { ...process.env, DEEPSCIENTIST_MATH_LEAN_LOCK: path.join(root, 'compile.lock') },
        },
      );
      expect(result).toMatchObject({ exitCode: 0, stdout: 'pinned input' });
      expect(result.stderr).toBe('');
      expect(lockEvents).toEqual(['lean_lock_waiting', 'lean_lock_acquired']);
    } finally {
      fs.closeSync(descriptor);
    }
  });

  it('bounds graceful shutdown when a child ignores EOF and TERM', async () => {
    const child = spawn(
      process.execPath,
      ['-e', "process.on('SIGTERM', () => {}); process.stdout.write('ready'); setInterval(() => {}, 1000)"],
      { detached: process.platform !== 'win32', stdio: 'pipe' },
    );
    await new Promise(resolve => child.stdout!.once('data', resolve));
    await closeMathProcess(child, true, 20);
    expect(child.signalCode).toBe('SIGKILL');
    if (process.platform !== 'win32') expect(await confirmMathProcessStopped(child)).toEqual({ status: 'stopped' });
  });

  it.skipIf(process.platform === 'win32')(
    'does not turn a fallback cleanup resolution into confirmed writer exit',
    async () => {
      vi.useFakeTimers();
      const child = Object.assign(new EventEmitter(), {
        pid: 424242,
        exitCode: null,
        signalCode: null,
        stdin: { destroy: vi.fn() },
        stdout: { destroy: vi.fn() },
        stderr: { destroy: vi.fn() },
      }) as unknown as ChildProcess;
      const kill = vi.spyOn(process, 'kill').mockImplementation((_pid, signal) => {
        if (signal === 0) throw Object.assign(new Error('No process'), { code: 'ESRCH' });
        return true;
      });
      try {
        const closed = closeMathProcess(child, false, 0);
        await vi.advanceTimersByTimeAsync(1000);
        await closed;
        expect(await confirmMathProcessStopped(child, 0)).toEqual({
          status: 'unconfirmed',
          reason: 'process-exit-unconfirmed',
        });
      } finally {
        kill.mockRestore();
        vi.useRealTimers();
      }
    },
  );

  it.skipIf(process.platform === 'win32')(
    'requires both observed child exit and an absent owned process group',
    async () => {
      const child = { pid: 424242, exitCode: 0, signalCode: null } as ChildProcess;
      const kill = vi.spyOn(process, 'kill').mockReturnValue(true);
      try {
        expect(await confirmMathProcessStopped(child, 0)).toEqual({
          status: 'unconfirmed',
          reason: 'process-group-active',
        });
        kill.mockImplementation(() => {
          throw Object.assign(new Error('No permission'), { code: 'EPERM' });
        });
        expect(await confirmMathProcessStopped(child, 0)).toEqual({
          status: 'unconfirmed',
          reason: 'process-group-unavailable',
        });
        kill.mockImplementation(() => {
          throw Object.assign(new Error('No process'), { code: 'ESRCH' });
        });
        expect(await confirmMathProcessStopped(child, 0)).toEqual({ status: 'stopped' });
      } finally {
        kill.mockRestore();
      }
    },
  );
  const namespaceLauncher = () => {
    const info = new PassThrough();
    const child = Object.assign(new EventEmitter(), {
      pid: 424242,
      exitCode: null,
      signalCode: null,
      stdio: [null, null, null, info],
    }) as unknown as ChildProcess;
    const exit = () => {
      Object.assign(child, { signalCode: 'SIGKILL' });
      child.emit('exit', null, 'SIGKILL');
    };
    return { child, info, exit };
  };

  it.skipIf(process.platform !== 'linux')('reaps the verified namespace init after its launcher exits', async () => {
    const { child, info, exit } = namespaceLauncher();
    const pid = 424243;
    const gone = Object.assign(new Error('No process'), { code: 'ESRCH' });
    let live = true;
    const readFile = fs.readFileSync;
    const read = vi.spyOn(fs, 'readFileSync').mockImplementation((file, options) => {
      if (file === `/proc/${pid}/status`) return `NSpid:\t${pid}\t1\n`;
      if (file === `/proc/${pid}/stat`) {
        if (!live) throw gone;
        return `${pid} (init) S ${'0 '.repeat(18)}1234`;
      }
      return readFile(file, options);
    });
    const link = vi.spyOn(fs, 'readlinkSync').mockReturnValue('pid:[4321]');
    const kill = vi.spyOn(process, 'kill').mockImplementation((target, signal) => {
      if (target === pid && signal === 'SIGKILL') {
        live = false;
        return true;
      }
      if (target === -child.pid! && signal === 0) throw gone;
      throw new Error(`unexpected signal ${signal} to ${target}`);
    });
    try {
      const identity = watchMathProcessNamespace(child, 3);
      info.write('{"child-pid":');
      info.end(`${pid},"pid-namespace":4321}`);
      await expect(identity).resolves.toMatchObject({ pid, startTime: '1234', pidNamespace: 'pid:[4321]' });
      expect(kill).not.toHaveBeenCalled();
      exit();
      expect(kill).toHaveBeenCalledWith(pid, 'SIGKILL');
      expect(await confirmMathProcessStopped(child, 0)).toEqual({ status: 'stopped' });
    } finally {
      kill.mockRestore();
      link.mockRestore();
      read.mockRestore();
    }
  });

  it.skipIf(process.platform !== 'linux')(
    'cannot confirm a signalled launcher with a missing init report',
    async () => {
      const { child, info, exit } = namespaceLauncher();
      const kill = vi.spyOn(process, 'kill').mockImplementation(() => {
        throw Object.assign(new Error('No process'), { code: 'ESRCH' });
      });
      try {
        const identity = watchMathProcessNamespace(child, 3);
        info.end();
        await expect(identity).rejects.toThrow('math_harness_process_identity_unavailable');
        exit();
        expect(await confirmMathProcessStopped(child, 0)).toEqual({
          status: 'unconfirmed',
          reason: 'process-identity-unavailable',
        });
        expect(kill.mock.calls).toEqual([[-child.pid!, 0]]);
      } finally {
        kill.mockRestore();
      }
    },
  );

  // Codex starts sandbox helpers in their own process groups inside its session.
  // `set -m` gives the background sleep its own group, so a group signal misses it.
  const spawnSessionWithStrayGroup = (keepLeader: boolean) => {
    const child = spawn(
      '/bin/bash',
      ['-c', `set -m; sleep 30 >/dev/null 2>&1 & echo $!; ${keepLeader ? 'sleep 30' : 'exit 0'}`],
      { detached: true, stdio: ['ignore', 'pipe', 'ignore'] },
    );
    trackMathProcessSession(child);
    const stray = new Promise<number>(resolve =>
      child.stdout!.once('data', chunk => resolve(Number(String(chunk).trim()))),
    );
    return { child, stray };
  };
  const alive = (pid: number) => {
    try {
      return !['Z', 'X'].includes(fs.readFileSync(`/proc/${pid}/stat`, 'utf8').split(') ')[1][0]);
    } catch {
      return false;
    }
  };
  const pgid = (pid: number) => Number(fs.readFileSync(`/proc/${pid}/stat`, 'utf8').split(') ')[1].split(' ')[2]);

  it.skipIf(process.platform !== 'linux')(
    'reaps session members in other process groups before confirming stop',
    async () => {
      const { child, stray } = spawnSessionWithStrayGroup(false);
      const pid = await stray;
      try {
        await new Promise(resolve => child.once('close', resolve));
        expect(alive(pid)).toBe(true);
        expect(pgid(pid)).not.toBe(child.pid);
        expect(() => process.kill(-child.pid!, 0)).toThrow();
        expect(await confirmMathProcessStopped(child)).toEqual({ status: 'stopped' });
        expect(alive(pid)).toBe(false);
      } finally {
        try {
          process.kill(pid, 'SIGKILL');
        } catch {
          /* reaped */
        }
      }
    },
  );

  it.skipIf(process.platform !== 'linux')('cannot confirm session stop when /proc cannot be listed', async () => {
    const { child, exit } = namespaceLauncher();
    trackMathProcessSession(child);
    exit();
    const readdir = fs.readdirSync;
    const list = vi.spyOn(fs, 'readdirSync').mockImplementation((file, options) => {
      if (file === '/proc') throw Object.assign(new Error('No permission'), { code: 'EACCES' });
      return readdir(file, options);
    });
    const kill = vi.spyOn(process, 'kill').mockImplementation(() => {
      throw Object.assign(new Error('No process'), { code: 'ESRCH' });
    });
    try {
      expect(await confirmMathProcessStopped(child, 0)).toEqual({
        status: 'unconfirmed',
        reason: 'process-group-unavailable',
      });
      expect(list).toHaveBeenCalledWith('/proc');
    } finally {
      kill.mockRestore();
      list.mockRestore();
    }
  });

  it.skipIf(process.platform !== 'linux').each([false, true])(
    'cannot confirm session stop with a late survivor (recycled leader: %s)',
    async recycled => {
      const { child, exit } = namespaceLauncher();
      const sid = child.pid!,
        survivor = sid + 1;
      const gone = Object.assign(new Error('No process'), { code: 'ESRCH' });
      const stat = (pid: number, session: number, start: number) =>
        `${pid} (worker) S 1 ${pid} ${session} ${'0 '.repeat(15)}${start}\n`;
      const readFile = fs.readFileSync;
      const read = vi.spyOn(fs, 'readFileSync').mockImplementation((file, options) => {
        if (file === '/proc/uptime') return '100.00 0.00';
        if (file === `/proc/${survivor}/stat`) return stat(survivor, sid, 10001);
        if (file === `/proc/${sid}/stat`) {
          if (recycled) return stat(sid, sid + 2, 10002);
          throw gone;
        }
        return readFile(file, options);
      });
      const readdir = fs.readdirSync;
      const list = vi.spyOn(fs, 'readdirSync').mockImplementation((file, options) => {
        if (file === '/proc') return [String(survivor), ...(recycled ? [String(sid)] : [])];
        return readdir(file, options);
      });
      const existsSync = fs.existsSync;
      const exists = vi.spyOn(fs, 'existsSync').mockImplementation(file => {
        if (file === `/proc/${sid}`) return recycled;
        return existsSync(file);
      });
      const kill = vi.spyOn(process, 'kill').mockImplementation(() => {
        throw gone;
      });
      try {
        trackMathProcessSession(child);
        exit();
        expect(await confirmMathProcessStopped(child, 0)).toEqual({
          status: 'unconfirmed',
          reason: 'process-group-unavailable',
        });
        expect(kill.mock.calls).toEqual([[-sid, 0]]);
      } finally {
        kill.mockRestore();
        exists.mockRestore();
        list.mockRestore();
        read.mockRestore();
      }
    },
  );

  it.skipIf(process.platform !== 'linux')('kills session members left behind when closing a live writer', async () => {
    const { child, stray } = spawnSessionWithStrayGroup(true);
    const pid = await stray;
    try {
      await closeMathProcess(child, false, 100);
      for (let i = 0; i < 40 && alive(pid); i++) await new Promise(resolve => setTimeout(resolve, 25));
      expect(alive(pid)).toBe(false);
      expect(await confirmMathProcessStopped(child, 0)).toEqual({ status: 'stopped' });
    } finally {
      try {
        process.kill(pid, 'SIGKILL');
      } catch {
        /* reaped */
      }
    }
  });

  it.skipIf(process.platform !== 'linux')(
    'does not sweep a session first tracked after its leader exited',
    async () => {
      // Without an observed exit time, a live member may belong to a later session that reused the sid.
      const child = spawn('/bin/bash', ['-c', 'set -m; sleep 30 >/dev/null 2>&1 & echo $!; exit 0'], {
        detached: true,
        stdio: ['ignore', 'pipe', 'ignore'],
      });
      const pid = await new Promise<number>(resolve =>
        child.stdout!.once('data', chunk => resolve(Number(String(chunk).trim()))),
      );
      try {
        await new Promise(resolve => child.once('close', resolve));
        expect(alive(pid)).toBe(true);
        expect(await confirmMathProcessStopped(child, 0)).toEqual({ status: 'stopped' });
        expect(alive(pid)).toBe(true);
      } finally {
        try {
          process.kill(pid, 'SIGKILL');
        } catch {
          /* reaped */
        }
      }
    },
  );

  it('does not report a missing executable as started', async () => {
    const result = await runMathProcess('/nonexistent/math-command', [], { cwd: os.tmpdir(), timeoutMs: 1000 });
    expect(result).toMatchObject({ started: false, errorCode: 'ENOENT', timedOut: false });
  });

  it.each(['head', 'tail'] as const)(
    'bounds %s output in bytes while hashing the complete stream',
    async outputCapture => {
      const output = 'start' + '数😀'.repeat(3000) + 'end';
      const result = await runMathProcess(process.execPath, ['-e', `process.stdout.write(${JSON.stringify(output)})`], {
        cwd: os.tmpdir(),
        timeoutMs: 5000,
        outputCapture,
      });
      expect(result).toMatchObject({
        started: true,
        exitCode: 0,
        stdoutSha256: crypto.createHash('sha256').update(output).digest('hex'),
      });
      expect(Buffer.byteLength(result.stdout)).toBeLessThanOrEqual(MATH_PROCESS_OUTPUT_LIMIT);
      expect(result.stdout).not.toContain('�');
      expect(outputCapture === 'head' ? output.startsWith(result.stdout) : output.endsWith(result.stdout)).toBe(true);
      expect(limitMathOutput('😀', 3, outputCapture)).toBe('');
    },
  );

  it('retains a true output prefix when a character crossing the byte limit arrives before a later chunk', async () => {
    const prefix = 'x'.repeat(MATH_PROCESS_OUTPUT_LIMIT - 1);
    const script = `process.stdout.write(${JSON.stringify(prefix)}); setTimeout(() => {
      process.stdout.write('😀'); setTimeout(() => process.stdout.write('a'), 20); }, 20);`;
    const result = await runMathProcess(process.execPath, ['-e', script], {
      cwd: os.tmpdir(),
      timeoutMs: 5000,
      outputCapture: 'head',
    });
    expect(result.stdout).toBe(prefix);
  });

  it.each(['head', 'tail'] as const)(
    'retains bounded %s reports larger than the default limit for batched checks',
    async outputCapture => {
      const outputLimit = MATH_PROCESS_OUTPUT_LIMIT * 2;
      const output = 'start' + 'x'.repeat(outputLimit) + 'end';
      const result = await runMathProcess(process.execPath, ['-e', `process.stdout.write(${JSON.stringify(output)})`], {
        cwd: os.tmpdir(),
        timeoutMs: 5000,
        outputCapture,
        outputLimit,
      });
      expect(result.exitCode).toBe(0);
      expect(result.stdout).toBe(outputCapture === 'head' ? output.slice(0, outputLimit) : output.slice(-outputLimit));
      expect(result.stdoutSha256).toBe(crypto.createHash('sha256').update(output).digest('hex'));
    },
  );

  it.skipIf(process.platform === 'win32')('kills descendants after their wrapper has already exited', async () => {
    const root = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'math-process-')));
    roots.push(root);
    const marker = path.join(root, 'child.pid');
    const script = `const child = require('node:child_process').spawn(process.execPath, ['-e', 'setInterval(() => {}, 1000)'], { stdio: ['ignore', 1, 2] });
      require('node:fs').writeFileSync(${JSON.stringify(marker)}, String(child.pid)); child.unref();`;
    let pid: number | undefined;
    try {
      const result = await runMathProcess(process.execPath, ['-e', script], {
        cwd: root,
        timeoutMs: 600,
        stopGraceMs: 0,
      });
      pid = Number(fs.readFileSync(marker, 'utf8'));
      expect(result).toMatchObject({ started: true, timedOut: true });
      await expect
        .poll(() => {
          try {
            process.kill(pid!, 0);
            return process.platform === 'linux' && /\) Z /.test(fs.readFileSync(`/proc/${pid}/stat`, 'utf8'));
          } catch {
            return true;
          }
        })
        .toBe(true);
    } finally {
      if (pid === undefined && fs.existsSync(marker)) pid = Number(fs.readFileSync(marker, 'utf8'));
      if (pid)
        try {
          process.kill(pid, 'SIGKILL');
        } catch {
          /* Already reaped. */
        }
    }
  });
});
