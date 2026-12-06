import crypto from 'node:crypto';
import { spawn, type ChildProcess } from 'node:child_process';
import fs from 'node:fs';
import {
  confirmHarnessProcessStopped,
  readHarnessProcessIdentity,
  type HarnessProcessIdentity as MathProcessNamespace,
} from './mathProcessIdentity';
import path from 'node:path';
import { StringDecoder } from 'node:string_decoder';
import type { Readable } from 'node:stream';
import { setTimeout as delay } from 'node:timers/promises';
import { nativeProcess } from './nativeProcess';

export const MATH_PROCESS_OUTPUT_LIMIT = 12_000;

export type MathProcessResult = {
  started: boolean;
  exitCode: number | null;
  signal: NodeJS.Signals | null;
  stdout: string;
  stderr: string;
  stdoutSha256: string;
  stderrSha256: string;
  timedOut: boolean;
  aborted: boolean;
  durationMs: number;
  errorCode?: string;
  errorMessage?: string;
};

const PROCESS_STOP_GRACE_MS = 1_000;
export type LeanLockProgress = (event: 'lean_lock_waiting' | 'lean_lock_acquired') => void;

/** Share a compile slot across solver processes; waiting uses the normal cancellation and deadline. */
export function runLeanProcess(
  command: string,
  args: string[],
  options: Parameters<typeof runMathProcess>[2] & {
    bwrapPidNamespace?: boolean;
    onLockProgress?: LeanLockProgress;
  },
) {
  const lock = (options.env ?? process.env).DEEPSCIENTIST_MATH_LEAN_LOCK;
  // Keep inherited mount FDs and the optional progress pipe in their original slots.
  const descriptor = 3 + (options.inheritedFds?.length ?? 0);
  if (options.bwrapPidNamespace) {
    const namespaceInfoDescriptor = descriptor + (lock || options.onExtraPipe ? 1 : 0);
    args = ['--info-fd', String(namespaceInfoDescriptor), ...args];
    options = { ...options, namespaceInfoDescriptor };
  }
  if (!lock) return runMathProcess(command, args, options);
  if (process.platform !== 'linux' || !path.isAbsolute(lock))
    throw new Error('math_lean_lock_requires_absolute_linux_path');
  const progress = options.onLockProgress ?? (event => console.error(JSON.stringify({ event, at: Date.now() })));
  if (!options.signal?.aborted) progress('lean_lock_waiting');
  // A separate pipe reports acquisition without changing Lean output or inherited input descriptors.
  return runMathProcess(
    '/usr/bin/flock',
    ['--exclusive', lock, '/bin/sh', '-c', `printf 1 >&${descriptor}; exec "$@"`, 'math-lean-lock', command, ...args],
    {
      ...options,
      onExtraPipe: stream => stream.once('data', () => progress('lean_lock_acquired')),
    },
  );
}

/** Bound UTF-8 bytes without introducing a partial character at either edge. */
export function limitMathOutput(
  value: string,
  limit = MATH_PROCESS_OUTPUT_LIMIT,
  capture: 'head' | 'tail' = 'tail',
): string {
  if (Buffer.byteLength(value) <= limit) return value;
  const bytes = Buffer.from(value);
  if (capture === 'head') return new StringDecoder('utf8').write(bytes.subarray(0, limit));
  let start = bytes.length - limit;
  while (start < bytes.length && (bytes[start] & 0xc0) === 0x80) start++;
  return bytes.subarray(start).toString('utf8');
}

export const stopMathProcess = (child: ChildProcess, signal: NodeJS.Signals): void => {
  if (nativeProcess && child.pid && (signal === 'SIGTERM' || signal === 'SIGKILL')) {
    const ticks = sessionExitTicks.get(child);
    if (!childExited(child) || ticks !== undefined) nativeProcess.signal(child.pid, signal, ticks);
    return;
  }
  if (process.platform !== 'win32' && child.pid) {
    try {
      process.kill(-child.pid, signal);
      return;
    } catch {
      // Fall through when the process group has already exited or could not be created.
    }
  }
  if (child.exitCode !== null || child.signalCode !== null) return;
  try {
    child.kill(signal);
  } catch {
    // The process may have exited between the state check and kill.
  }
};

export type MathProcessStopReceipt = Readonly<
  | { status: 'stopped' }
  | {
      status: 'unconfirmed';
      reason:
        | 'process-exit-unconfirmed'
        | 'process-identity-unavailable'
        | 'unsupported-platform'
        | 'process-group-active'
        | 'process-group-unavailable'
        | 'process-session-active';
    }
>;

const sessionExitTicks = new WeakMap<ChildProcess, number>();
const trackedSessions = new WeakSet<ChildProcess>();
const trackedExitWithoutClock = new WeakSet<ChildProcess>();
const childExited = (child: ChildProcess) => typeof child.exitCode === 'number' || typeof child.signalCode === 'string';
const noteSessionExit = (child: ChildProcess): void => {
  if (sessionExitTicks.has(child)) return;
  if (nativeProcess) {
    const ticks = nativeProcess.exitTicks();
    if (typeof ticks === 'number') sessionExitTicks.set(child, ticks);
    else trackedExitWithoutClock.add(child);
    return;
  }
  // /proc/uptime and /proc/<pid>/stat starttime share the boot clock; Linux USER_HZ is 100.
  // Parse centiseconds as digits: 329484.29 * 100 is 32948428.99... in floating point.
  let uptime: RegExpExecArray | null = null;
  try {
    uptime = /^(\d+)\.(\d\d)\s/u.exec(fs.readFileSync('/proc/uptime', 'utf8'));
  } catch {
    /* Without a clock reading no member can prove session continuity. */
  }
  if (uptime) sessionExitTicks.set(child, Number(uptime[1]) * 100 + Number(uptime[2]));
  else trackedExitWithoutClock.add(child);
};

/** Record when an owned detached child exits so a later session sweep can prove its session id was not reused. */
export function trackMathProcessSession(child: ChildProcess): void {
  if (process.platform !== 'linux' || trackedSessions.has(child)) return;
  trackedSessions.add(child);
  // A child that already exited has no observed exit time: reading the clock now would admit
  // any process started since, including members of an unrelated session that reused the sid.
  if (!childExited(child) && typeof child.once === 'function') child.once('exit', () => noteSessionExit(child));
}

type SessionMember = { pid: number; start: string };
const readSessionMember = (pid: string, sid: number) => {
  let stat: string;
  try {
    stat = fs.readFileSync(`/proc/${pid}/stat`, 'utf8');
  } catch {
    return undefined;
  }
  const fields = stat.slice(stat.lastIndexOf(')') + 2).split(' ');
  return Number(fields[3]) === sid ? { state: fields[0], ppid: Number(fields[1]), start: fields[19] } : undefined;
};

/** Live members of a detached child's session that outlived it.
 * Codex starts sandbox helpers in their own process groups, so a group signal
 * misses them; a bwrap child stranded before PR_SET_PDEATHSIG then waits forever.
 * Linux keeps a session id reserved while any member lives, so a member started
 * no later than the observed leader exit proves the session was never reused. */
function leakedSessionMembers(child: ChildProcess): SessionMember[] | null {
  const sid = child.pid;
  if (process.platform !== 'linux' || !sid || !childExited(child)) return [];
  // Only an exit observed while tracked bounds the session; untracked children are not swept.
  const exitTicks = sessionExitTicks.get(child);
  if (exitTicks === undefined) return trackedExitWithoutClock.has(child) ? null : [];
  let entries: string[];
  try {
    entries = fs.readdirSync('/proc');
  } catch {
    return null;
  }
  const members: SessionMember[] = [];
  let continuous = false;
  for (const entry of entries) {
    if (!/^\d+$/.test(entry)) continue;
    const member = readSessionMember(entry, sid);
    if (!member) continue;
    if (Number(member.start) <= exitTicks) continuous = true;
    if (member.state !== 'Z' && member.state !== 'X') members.push({ pid: Number(entry), start: member.start });
  }
  if (!members.length) return members;
  // A live leader PID can have been recycled. In either case, only signal a session with proven continuity.
  const leader = readSessionMember(String(sid), sid);
  const recycled = leader ? leader.state !== 'Z' || leader.ppid !== process.pid : fs.existsSync(`/proc/${sid}`);
  return continuous && !recycled ? members : null;
}

const killSessionMembers = (child: ChildProcess, members: readonly SessionMember[]): void => {
  for (const member of members) {
    // Re-read identity right before the signal so a recycled pid is never hit.
    if (readSessionMember(String(member.pid), child.pid!)?.start !== member.start) continue;
    try {
      process.kill(member.pid, 'SIGKILL');
    } catch {
      /* Already exited. */
    }
  }
};

/** Native cleanup pins each verified member with a pidfd before signalling it. */
function sweepExitedSession(child: ChildProcess): number | null {
  if (!childExited(child) || !child.pid) return 0;
  if (nativeProcess) {
    const ticks = sessionExitTicks.get(child);
    if (ticks === undefined) return trackedExitWithoutClock.has(child) ? null : 0;
    return nativeProcess.sweep(child.pid, ticks);
  }
  const members = leakedSessionMembers(child);
  if (!members) return null;
  killSessionMembers(child, members);
  return members.length;
}

type NamespaceWatch = {
  identity: Promise<MathProcessNamespace>;
  ready: Promise<void>;
  settled: boolean;
  value?: MathProcessNamespace;
  absent?: boolean;
};
const namespaceWatches = new WeakMap<ChildProcess, NamespaceWatch>();
const NAMESPACE_INFO_LIMIT = 4096;
const NAMESPACE_INFO_TIMEOUT_MS = 10_000;
const NAMESPACE_STOP_WAIT_MS = 2_000;

function mathProcessNamespaceState(identity: MathProcessNamespace): 'stopped' | 'active' | 'unavailable' {
  const receipt = confirmHarnessProcessStopped(identity);
  if (receipt.status === 'stopped') return 'stopped';
  return receipt.reason === 'process-group-active' ? 'active' : 'unavailable';
}

/** Kill a namespace init its launcher left behind; killing a PID namespace's init ends every process in it. */
function reapMathProcessNamespace(child: ChildProcess, force = false): void {
  const identity = namespaceWatches.get(child)?.value;
  if (!identity || (!force && !childExited(child))) return;
  if (nativeProcess) return nativeProcess.reap(identity);
  if (mathProcessNamespaceState(identity) !== 'active') return;
  try {
    process.kill(identity.pid, 'SIGKILL');
  } catch {
    /* Already exited. */
  }
}

/** Read the bwrap `--info-fd` pipe a child was spawned with.
 * With `--unshare-pid` the init runs in its own session (`--new-session`), outside the launcher's group and
 * session sweeps; a launcher killed before the init sets PR_SET_PDEATHSIG strands it, holding our pipes open.
 * Stop paths therefore wait for this report before signalling and kill the verified init once the launcher
 * has exited. */
export function watchMathProcessNamespace(
  child: ChildProcess,
  descriptor: number,
  timeoutMs = NAMESPACE_INFO_TIMEOUT_MS,
): Promise<MathProcessNamespace> {
  const existing = namespaceWatches.get(child);
  if (existing) return existing.identity;
  const stream = child.stdio[descriptor] as Readable | null | undefined;
  const watch = { settled: false } as NamespaceWatch;
  watch.identity = new Promise<MathProcessNamespace>((resolve, reject) => {
    if (!stream) {
      watch.settled = true;
      return reject(new Error('math_harness_process_identity_unavailable'));
    }
    let text = '';
    const settle = (error: Error | undefined, value?: MathProcessNamespace) => {
      if (watch.settled) return;
      watch.settled = true;
      clearTimeout(timer);
      stream.off('data', data).off('end', unavailable).off('close', unavailable).off('error', unavailable);
      child.off('close', unavailable).off('error', unavailable);
      stream.destroy();
      if (value) {
        watch.value = value;
        reapMathProcessNamespace(child);
        resolve(value);
      } else reject(error);
    };
    const unavailable = () => settle(new Error('math_harness_process_identity_unavailable'));
    const data = (chunk: Buffer | string) => {
      text += String(chunk);
      if (Buffer.byteLength(text) > NAMESPACE_INFO_LIMIT)
        return settle(new Error('math_harness_process_identity_invalid'));
      let info: unknown;
      try {
        info = JSON.parse(text);
      } catch {
        return;
      }
      const record = info && typeof info === 'object' && !Array.isArray(info) ? (info as Record<string, unknown>) : {};
      try {
        settle(undefined, readHarnessProcessIdentity(record));
      } catch (error) {
        const pid = record['child-pid'];
        watch.absent =
          typeof pid === 'number' && Number.isSafeInteger(pid) && pid > 1 && !fs.existsSync(`/proc/${pid}`);
        settle(error as Error);
      }
    };
    const timer = timeoutMs > 0 ? setTimeout(unavailable, timeoutMs).unref() : undefined;
    stream.on('data', data).once('end', unavailable).once('close', unavailable).once('error', unavailable);
    child.once('close', unavailable).once('error', unavailable);
  });
  watch.ready = watch.identity.then(
    () => undefined,
    () => undefined,
  );
  namespaceWatches.set(child, watch);
  child.once('exit', () => reapMathProcessNamespace(child));
  return watch.identity;
}

/** Bounded wait for a still-pending namespace report before the first stop signal. */
const namespacePending = (child: ChildProcess): Promise<void> | undefined => {
  const watch = namespaceWatches.get(child);
  if (!watch || watch.settled || childExited(child)) return undefined;
  return new Promise(resolve => {
    const done = () => {
      clearTimeout(timer);
      child.off('exit', done);
      resolve();
    };
    const timer = setTimeout(done, NAMESPACE_STOP_WAIT_MS);
    child.once('exit', done);
    void watch.ready.then(done);
  });
};

const namespaceStopState = (child: ChildProcess): 'stopped' | 'active' | 'unavailable' | 'pending' => {
  const watch = namespaceWatches.get(child);
  if (!watch) return 'stopped';
  if (watch.value) return mathProcessNamespaceState(watch.value);
  if (!watch.settled) return 'pending';
  // Without a report, a launcher that exited by itself stranded nothing; one ended by a signal may have.
  return watch.absent || child.signalCode === null ? 'stopped' : 'unavailable';
};

/** A bounded close is cleanup, not proof that the owned writer process group has exited. */
export async function confirmMathProcessStopped(
  child: ChildProcess,
  timeoutMs = 1000,
): Promise<MathProcessStopReceipt> {
  if (process.platform === 'win32') return { status: 'unconfirmed', reason: 'unsupported-platform' };
  if (!Number.isSafeInteger(child.pid) || child.pid! <= 0)
    return { status: 'unconfirmed', reason: 'process-identity-unavailable' };
  trackMathProcessSession(child);
  const deadline = Date.now() + Math.max(0, timeoutMs);
  for (;;) {
    const exited = typeof child.exitCode === 'number' || typeof child.signalCode === 'string';
    let group: 'absent' | 'active';
    if (nativeProcess) {
      const state = nativeProcess.probe(child.pid!);
      if (state === 'unavailable') return { status: 'unconfirmed', reason: 'process-group-unavailable' };
      group = state;
    } else
      try {
        process.kill(-child.pid!, 0);
        group = 'active';
      } catch (error) {
        if ((error as NodeJS.ErrnoException).code !== 'ESRCH')
          return { status: 'unconfirmed', reason: 'process-group-unavailable' };
        group = 'absent';
      }
    const members = exited && group === 'absent' ? sweepExitedSession(child) : 0;
    const namespace = namespaceStopState(child);
    if (exited && group === 'absent' && members === 0 && namespace === 'stopped') return { status: 'stopped' };
    if (exited) reapMathProcessNamespace(child);
    if (members === null) return { status: 'unconfirmed', reason: 'process-group-unavailable' };
    if (exited && group === 'absent' && namespace === 'unavailable')
      return { status: 'unconfirmed', reason: 'process-identity-unavailable' };
    const remaining = deadline - Date.now();
    if (remaining <= 0)
      return {
        status: 'unconfirmed',
        reason: !exited
          ? 'process-exit-unconfirmed'
          : group === 'active'
            ? 'process-group-active'
            : namespace === 'pending'
              ? 'process-identity-unavailable'
              : 'process-session-active',
      };
    await delay(Math.min(25, remaining));
  }
}

/** Cleanup has a finite deadline even when solving has none. Launch owned children detached on POSIX. */
export function closeMathProcess(child: ChildProcess, gracefulInput = false, graceMs = 3_000): Promise<void> {
  trackMathProcessSession(child);
  const pending = namespacePending(child);
  return pending
    ? pending.then(() => closeNow(child, gracefulInput, graceMs))
    : closeNow(child, gracefulInput, graceMs);
}

function closeNow(child: ChildProcess, gracefulInput: boolean, graceMs: number): Promise<void> {
  return new Promise(resolve => {
    let force: NodeJS.Timeout | undefined, fallback: NodeJS.Timeout | undefined;
    const finish = () => {
      clearTimeout(force);
      clearTimeout(fallback);
      child.off('close', finish);
      stopMathProcess(child, 'SIGKILL');
      sweepExitedSession(child);
      reapMathProcessNamespace(child, true);
      resolve();
    };
    if ((child.exitCode !== null || child.signalCode !== null) && child.stdout?.closed && child.stderr?.closed)
      return finish();
    child.once('close', finish);
    if (gracefulInput) child.stdin?.end();
    else stopMathProcess(child, 'SIGTERM');
    force = setTimeout(() => {
      stopMathProcess(child, 'SIGKILL');
      fallback = setTimeout(() => {
        child.stdin?.destroy();
        child.stdout?.destroy();
        child.stderr?.destroy();
        finish();
      }, PROCESS_STOP_GRACE_MS);
    }, graceMs);
  });
}

export const runMathProcess = (
  command: string,
  args: string[],
  options: {
    cwd: string;
    timeoutMs: number;
    signal?: AbortSignal;
    env?: NodeJS.ProcessEnv;
    stdin?: string;
    outputCapture?: 'head' | 'tail';
    outputLimit?: number;
    stopGraceMs?: number;
    onDuplexSpawn?: (child: ChildProcess) => void;
    /** Observe compiler bytes before bounded stdout/stderr capture discards them. */
    onOutput?: (stream: 'stdout' | 'stderr', chunk: Buffer | string) => void;
    inheritedFds?: readonly number[];
    onExtraPipe?: (stream: Readable) => void;
    /** Descriptor of a bwrap `--info-fd` pipe, allocated after inherited fds and the extra pipe. */
    namespaceInfoDescriptor?: number;
  },
): Promise<MathProcessResult> =>
  new Promise(resolve => {
    const extraDescriptor = 3 + (options.inheritedFds?.length ?? 0);
    if (
      options.namespaceInfoDescriptor !== undefined &&
      options.namespaceInfoDescriptor !== extraDescriptor + (options.onExtraPipe ? 1 : 0)
    )
      throw new Error('math_harness_info_descriptor_invalid');
    const startedAt = Date.now();
    let child: ChildProcess;
    let extraPipe: Readable | undefined;
    let stdout: Buffer = Buffer.alloc(0),
      stderr: Buffer = Buffer.alloc(0);
    const capture = (current: Buffer, chunk: Buffer | string): Buffer => {
      const bytes = typeof chunk === 'string' ? Buffer.from(chunk) : chunk;
      const limit = options.outputLimit ?? MATH_PROCESS_OUTPUT_LIMIT;
      if (options.outputCapture === 'head')
        return current.length >= limit ? current : Buffer.concat([current, bytes.subarray(0, limit - current.length)]);
      return Buffer.from(Buffer.concat([current, bytes]).subarray(-limit));
    };
    const decode = (bytes: Buffer): string => {
      let start = 0;
      if (options.outputCapture !== 'head') while (start < bytes.length && (bytes[start] & 0xc0) === 0x80) start++;
      return limitMathOutput(
        new StringDecoder('utf8').write(bytes.subarray(start)),
        options.outputLimit ?? MATH_PROCESS_OUTPUT_LIMIT,
        options.outputCapture,
      );
    };
    const stdoutHash = crypto.createHash('sha256');
    const stderrHash = crypto.createHash('sha256');
    let timedOut = false;
    let aborted = options.signal?.aborted || false;
    let processError: NodeJS.ErrnoException | undefined;
    let timeout: NodeJS.Timeout | undefined;
    let forceStopTimeout: NodeJS.Timeout | undefined;
    let fallbackTimeout: NodeJS.Timeout | undefined;
    let settled = false;
    let started = false;
    let stopping = false;

    const finish = (exitCode: number | null, signal: NodeJS.Signals | null): void => {
      if (settled) return;
      settled = true;
      if (stopping) {
        stopMathProcess(child, 'SIGKILL');
        sweepExitedSession(child);
        reapMathProcessNamespace(child, true);
      }
      if (timeout) clearTimeout(timeout);
      if (forceStopTimeout) clearTimeout(forceStopTimeout);
      if (fallbackTimeout) clearTimeout(fallbackTimeout);
      options.signal?.removeEventListener('abort', abort);
      resolve({
        started,
        exitCode,
        signal,
        stdout: decode(stdout),
        stderr: decode(stderr),
        stdoutSha256: stdoutHash.digest('hex'),
        stderrSha256: stderrHash.digest('hex'),
        timedOut,
        aborted,
        durationMs: Date.now() - startedAt,
        ...(processError?.code ? { errorCode: processError.code } : {}),
        ...(processError?.message ? { errorMessage: processError.message } : {}),
      });
    };

    const requestStop = (): void => {
      if (stopping || settled) return;
      stopping = true;
      const begin = () => {
        if (settled) return;
        stopMathProcess(child, options.stopGraceMs === 0 ? 'SIGKILL' : 'SIGTERM');
        forceStopTimeout = setTimeout(() => {
          stopMathProcess(child, 'SIGKILL');
          fallbackTimeout = setTimeout(() => {
            child.stdin?.destroy();
            child.stdout?.destroy();
            child.stderr?.destroy();
            extraPipe?.destroy();
            if (options.namespaceInfoDescriptor !== undefined) child.stdio[options.namespaceInfoDescriptor]?.destroy();
            finish(child.exitCode, child.signalCode);
          }, PROCESS_STOP_GRACE_MS);
        }, options.stopGraceMs ?? PROCESS_STOP_GRACE_MS);
      };
      const pending = namespacePending(child);
      if (pending) void pending.then(begin);
      else begin();
    };

    const abort = (): void => {
      aborted = true;
      requestStop();
    };

    try {
      child = spawn(command, args, {
        cwd: options.cwd,
        env: options.env || process.env,
        detached: process.platform !== 'win32',
        stdio: [
          options.stdin === undefined && !options.onDuplexSpawn ? 'ignore' : 'pipe',
          'pipe',
          'pipe',
          ...(options.inheritedFds ?? []),
          ...(options.onExtraPipe ? ['pipe' as const] : []),
          ...(options.namespaceInfoDescriptor === undefined ? [] : ['pipe' as const]),
        ],
      });
    } catch (error) {
      processError = error as NodeJS.ErrnoException;
      finish(null, null);
      return;
    }

    child.stdout?.on('data', (chunk: Buffer | string) => {
      if (settled) return;
      stdoutHash.update(chunk);
      options.onOutput?.('stdout', chunk);
      stdout = capture(stdout, chunk);
    });
    child.stderr?.on('data', (chunk: Buffer | string) => {
      if (settled) return;
      stderrHash.update(chunk);
      options.onOutput?.('stderr', chunk);
      stderr = capture(stderr, chunk);
    });
    trackMathProcessSession(child);
    if (options.namespaceInfoDescriptor !== undefined)
      // The compile lock may queue bwrap for longer than the RPC handshake timeout.
      // This process already has its own deadline and bounded stop wait.
      void watchMathProcessNamespace(child, options.namespaceInfoDescriptor, 0).catch(() => undefined);
    child.once('spawn', () => {
      started = true;
    });
    child.once('error', (error: NodeJS.ErrnoException) => {
      processError = error;
    });
    // A short-lived wrapper may close stdin before consuming the request
    // (for example after rejecting its arguments). Treat that expected
    // write-side failure as a normal process outcome instead of leaking an
    // unhandled EPIPE from the Writable stream.
    child.stdin?.on('error', (error: NodeJS.ErrnoException) => {
      if (error.code !== 'EPIPE') processError = error;
    });
    child.once('close', (exitCode, signal) => finish(exitCode, signal));

    if (options.onExtraPipe) {
      extraPipe = child.stdio[extraDescriptor] as Readable;
      options.onExtraPipe(extraPipe);
    }

    if (options.stdin !== undefined) child.stdin?.end(options.stdin);

    options.signal?.addEventListener('abort', abort, { once: true });
    if (aborted) {
      requestStop();
      return;
    }
    if (options.onDuplexSpawn) {
      options.onDuplexSpawn(child);
      return;
    }
    if (Number.isFinite(options.timeoutMs))
      timeout = setTimeout(() => {
        timedOut = true;
        requestStop();
      }, options.timeoutMs);
  });
