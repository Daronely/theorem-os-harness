import fs from 'node:fs';
import { nativeProcess } from './nativeProcess';
import type { MathProcessStopReceipt } from './mathProcess';

export type HarnessProcessIdentity = Readonly<{
  schema: 'theorem-os.harness-process-identity.v1';
  pid: number;
  startTime: string;
  bootId: string;
  pidNamespace: string;
}>;

function processStat(pid: number): { startTime: string; state: string } {
  const stat = fs.readFileSync(`/proc/${pid}/stat`, 'utf8');
  const fields = stat
    .slice(stat.lastIndexOf(')') + 2)
    .trim()
    .split(/\s+/u);
  if (!/^\d+$/u.test(fields[19] ?? '') || !/^[A-Za-z]$/u.test(fields[0] ?? ''))
    throw new Error('math_harness_process_identity_invalid');
  return { state: fields[0], startTime: fields[19] };
}

const processGone = (error: unknown) => ['ENOENT', 'ESRCH'].includes((error as NodeJS.ErrnoException).code ?? '');

/** bwrap writes host PID and namespace metadata through a private parent pipe before exec. */
export function readHarnessProcessIdentity(info: Record<string, unknown>): HarnessProcessIdentity {
  if (nativeProcess) return nativeProcess.identify(info);
  const pid = info['child-pid'],
    namespace = info['pid-namespace'];
  if (!Number.isSafeInteger(pid) || Number(pid) <= 1 || !Number.isSafeInteger(namespace) || Number(namespace) <= 0)
    throw new Error('math_harness_process_identity_invalid');
  const pidNamespace = `pid:[${namespace}]`;
  if (
    fs.readlinkSync(`/proc/${pid}/ns/pid`) !== pidNamespace ||
    fs
      .readFileSync(`/proc/${pid}/status`, 'utf8')
      .match(/^NSpid:\s+(.+)$/mu)?.[1]
      .trim()
      .split(/\s+/u)
      .at(-1) !== '1'
  )
    throw new Error('math_harness_process_identity_invalid');
  return {
    schema: 'theorem-os.harness-process-identity.v1',
    pid: Number(pid),
    startTime: processStat(Number(pid)).startTime,
    bootId: fs.readFileSync('/proc/sys/kernel/random/boot_id', 'utf8').trim(),
    pidNamespace,
  };
}

/** Namespace init death kills its descendants before it exits, including detached background writers. */
export function confirmHarnessProcessStopped(identity: HarnessProcessIdentity): MathProcessStopReceipt {
  if (process.platform !== 'linux') return { status: 'unconfirmed', reason: 'unsupported-platform' };
  if (nativeProcess) return nativeProcess.confirm(identity ?? null);
  if (
    !identity ||
    identity.schema !== 'theorem-os.harness-process-identity.v1' ||
    !Number.isSafeInteger(identity.pid) ||
    identity.pid <= 0 ||
    !/^\d+$/u.test(identity.startTime) ||
    !/^[a-f0-9-]{36}$/u.test(identity.bootId) ||
    !/^pid:\[\d+\]$/u.test(identity.pidNamespace)
  )
    return { status: 'unconfirmed', reason: 'process-identity-unavailable' };
  try {
    if (fs.readFileSync('/proc/sys/kernel/random/boot_id', 'utf8').trim() !== identity.bootId)
      return { status: 'stopped' };
    let current: ReturnType<typeof processStat>;
    try {
      current = processStat(identity.pid);
    } catch (error) {
      if (processGone(error)) return { status: 'stopped' };
      throw error;
    }
    if (current.startTime !== identity.startTime || ['Z', 'X', 'x'].includes(current.state))
      return { status: 'stopped' };
    let namespace: string;
    try {
      namespace = fs.readlinkSync(`/proc/${identity.pid}/ns/pid`);
    } catch (error) {
      if (processGone(error)) {
        // The process can exit after stat but before its namespace link is read.
        try {
          current = processStat(identity.pid);
        } catch (error) {
          if (processGone(error)) return { status: 'stopped' };
          throw error;
        }
        if (current.startTime !== identity.startTime || ['Z', 'X', 'x'].includes(current.state))
          return { status: 'stopped' };
      }
      throw error;
    }
    if (namespace !== identity.pidNamespace) return { status: 'unconfirmed', reason: 'process-identity-unavailable' };
    return { status: 'unconfirmed', reason: 'process-group-active' };
  } catch {
    return { status: 'unconfirmed', reason: 'process-group-unavailable' };
  }
}
