import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { assertMathCanonicalPath, isMathPathWithin } from '../math/paths';
import type { MathAgentOptions } from './agentSession';
import type { MathProcessStopReceipt } from '../math/mathProcess';

export type HarnessProcessIdentity = Readonly<{
  schema: 'theorem-os.harness-process-identity.v1';
  pid: number;
  startTime: string;
  bootId: string;
  pidNamespace: string;
}>;

function processStat(pid: number): { startTime: string; state: string } {
  const stat = fs.readFileSync(`/proc/${pid}/stat`, 'utf8');
  const fields = stat.slice(stat.lastIndexOf(')') + 2).trim().split(/\s+/u);
  if (!/^\d+$/u.test(fields[19] ?? '') || !/^[A-Za-z]$/u.test(fields[0] ?? ''))
    throw new Error('math_harness_process_identity_invalid');
  return { state: fields[0], startTime: fields[19] };
}

const processGone = (error: unknown) => ['ENOENT', 'ESRCH'].includes((error as NodeJS.ErrnoException).code ?? '');

/** bwrap writes host PID and namespace metadata through a private parent pipe before exec. */
export function readHarnessProcessIdentity(info: Record<string, unknown>): HarnessProcessIdentity {
  const pid = info['child-pid'], namespace = info['pid-namespace'];
  if (!Number.isSafeInteger(pid) || Number(pid) <= 0 || !Number.isSafeInteger(namespace) || Number(namespace) <= 0)
    throw new Error('math_harness_process_identity_invalid');
  const pidNamespace = `pid:[${namespace}]`;
  if (fs.readlinkSync(`/proc/${pid}/ns/pid`) !== pidNamespace ||
      fs.readFileSync(`/proc/${pid}/status`, 'utf8').match(/^NSpid:\s+(.+)$/mu)?.[1].trim().split(/\s+/u).at(-1) !== '1')
    throw new Error('math_harness_process_identity_invalid');
  return { schema: 'theorem-os.harness-process-identity.v1', pid: Number(pid), startTime: processStat(Number(pid)).startTime,
    bootId: fs.readFileSync('/proc/sys/kernel/random/boot_id', 'utf8').trim(), pidNamespace };
}

/** Namespace init death kills its descendants before it exits, including detached background writers. */
export function confirmHarnessProcessStopped(identity: HarnessProcessIdentity): MathProcessStopReceipt {
  if (process.platform !== 'linux') return { status: 'unconfirmed', reason: 'unsupported-platform' };
  if (!identity || identity.schema !== 'theorem-os.harness-process-identity.v1' || !Number.isSafeInteger(identity.pid) ||
      identity.pid <= 0 || !/^\d+$/u.test(identity.startTime) || !/^[a-f0-9-]{36}$/u.test(identity.bootId) ||
      !/^pid:\[\d+\]$/u.test(identity.pidNamespace))
    return { status: 'unconfirmed', reason: 'process-identity-unavailable' };
  try {
    if (fs.readFileSync('/proc/sys/kernel/random/boot_id', 'utf8').trim() !== identity.bootId) return { status: 'stopped' };
    let current: ReturnType<typeof processStat>;
    try { current = processStat(identity.pid); }
    catch (error) {
      if (processGone(error)) return { status: 'stopped' };
      throw error;
    }
    if (current.startTime !== identity.startTime || ['Z', 'X', 'x'].includes(current.state)) return { status: 'stopped' };
    let namespace: string;
    try { namespace = fs.readlinkSync(`/proc/${identity.pid}/ns/pid`); }
    catch (error) {
      if (processGone(error)) {
        // The process can exit after stat but before its namespace link is read.
        try { current = processStat(identity.pid); }
        catch (error) {
          if (processGone(error)) return { status: 'stopped' };
          throw error;
        }
        if (current.startTime !== identity.startTime || ['Z', 'X', 'x'].includes(current.state)) return { status: 'stopped' };
      }
      throw error;
    }
    if (namespace !== identity.pidNamespace)
      return { status: 'unconfirmed', reason: 'process-identity-unavailable' };
    return { status: 'unconfirmed', reason: 'process-group-active' };
  } catch { return { status: 'unconfirmed', reason: 'process-group-unavailable' }; }
}

/** Credential stores under the invoking user's home. Harness shells can read `/`, so these are masked;
 * native clients get their own profile through CODEX_HOME, CLAUDE_CONFIG_DIR and the XDG variables. */
export const HOST_CREDENTIAL_PATHS = ['.ssh', '.gnupg', '.password-store', '.aws', '.azure', '.kube', '.docker', '.config',
  '.claude', '.claude.json', '.codex/auth.json', '.codex/config.toml', '.gemini', '.grok', '.copilot', '.cloudflared',
  '.lark-cli', '.kaggle', '.netrc', '.git-credentials', '.npmrc', '.pypirc', '.local/state', '.local/share/opencode',
  '.local/share/keyrings', '.cache/huggingface/token', '.bash_history', '.zsh_history', '.python_history'] as const;

function hostHomes(): string[] {
  const homes = [os.homedir()];
  try { homes.push(os.userInfo().homedir); } catch { /* no passwd entry */ }
  return homes;
}

/** Existing canonical credential paths. A store that holds a path the launch needs (its workspace,
 * profile or executable) is masked entry by entry around that path; a store inside one stays visible.
 * Masking a directory hides its symlinks but not their targets, so a store's symlinked entries
 * are masked at their real paths too. Nothing that contains a home is ever masked. */
export function hostCredentialRoots(keep: readonly string[], homes: readonly string[] = hostHomes()): string[] {
  const roots = new Set<string>();
  const valid = homes.filter(home => home && path.isAbsolute(home) && path.resolve(home) !== '/');
  const seen = new Set<string>();
  keep = keep.map(target => { try { return fs.realpathSync(target); } catch { return path.resolve(target); } });
  const entries = (directory: string) => { try { return fs.readdirSync(directory); } catch { return []; } };
  const cover = (real: string) => {
    if (seen.has(real)) return;
    seen.add(real);
    if (real === '/' || keep.some(target => isMathPathWithin(target, real)) || valid.some(home => isMathPathWithin(real, home))) return;
    if (keep.some(target => isMathPathWithin(real, target))) {
      for (const entry of entries(real)) try { cover(fs.realpathSync(path.join(real, entry))); } catch { /* vanished */ }
      return;
    }
    roots.add(real);
    for (const entry of entries(real)) {
      const link = path.join(real, entry);
      try { if (fs.lstatSync(link).isSymbolicLink()) cover(fs.realpathSync(link)); } catch { /* dangling */ }
    }
  };
  for (const home of valid)
    for (const name of HOST_CREDENTIAL_PATHS) try { cover(fs.realpathSync(path.join(home, name))); } catch { /* absent */ }
  return [...roots].sort();
}

/** Native tool permissions do not constrain arbitrary shell children. Both CLI harnesses use this OS contract. */
export function prepareHarnessProcess(options: Pick<MathAgentOptions, 'workspace' | 'profile' | 'environment' |
  'hiddenRoots' | 'isolatedWorkspaceParent' | 'readOnlyWorkspace'>,
  executable: string, arguments_: readonly string[], infoDescriptor?: number) {
  if (process.platform !== 'linux' || !fs.existsSync('/usr/bin/bwrap'))
    throw new Error('math_harness_process_isolation_unavailable');
  for (const directory of [options.workspace, options.profile]) {
    assertMathCanonicalPath(directory);
    if (!fs.statSync(directory).isDirectory()) throw new Error('math_harness_directory_invalid');
  }
  if (isMathPathWithin(options.workspace, options.profile) || isMathPathWithin(options.profile, options.workspace))
    throw new Error('math_harness_profile_must_be_separate');
  const workspaceParent = options.isolatedWorkspaceParent;
  if (workspaceParent !== undefined) {
    assertMathCanonicalPath(workspaceParent);
    if (workspaceParent !== path.dirname(options.workspace) || workspaceParent === '/' ||
        isMathPathWithin(workspaceParent, options.profile)) throw new Error('math_harness_workspace_parent_invalid');
  }
  const scratch = path.join(options.workspace, '.scratch');
  const temporary = path.join(scratch, 'tmp');
  assertMathCanonicalPath(temporary);
  fs.mkdirSync(temporary, { recursive: true, mode: 0o700 });
  const env: NodeJS.ProcessEnv = { ...(options.environment ?? process.env), TMPDIR: temporary };
  for (const [key, name] of Object.entries({ XDG_CONFIG_HOME: 'config', XDG_DATA_HOME: 'data',
    XDG_STATE_HOME: 'state', XDG_CACHE_HOME: 'cache' })) {
    const directory = path.join(options.profile, 'xdg', name);
    assertMathCanonicalPath(directory);
    fs.mkdirSync(directory, { recursive: true, mode: 0o700 });
    env[key] = directory;
  }
  const hidden: string[] = [];
  const socketRoots = ['/run', '/tmp'].filter(root =>
    ![options.workspace, options.profile].some(directory => isMathPathWithin(root, directory)));
  for (const root of [...socketRoots, ...(options.hiddenRoots ?? [])]) {
    assertMathCanonicalPath(root);
    // Mask the existing parent when the protected path has not been created yet.
    // The mount namespace can then never expose a later host-side creation there.
    let mask = root;
    while (!fs.existsSync(mask)) mask = path.dirname(mask);
    if (mask === '/' || [options.workspace, options.profile].some(directory => isMathPathWithin(mask, directory)))
      throw new Error('math_harness_hidden_root_conflict');
    if (!hidden.some(parent => isMathPathWithin(parent, mask))) hidden.push(mask);
  }
  if (workspaceParent) hidden.push(workspaceParent);
  const lock = env.DEEPSCIENTIST_MATH_LEAN_LOCK;
  const launched = path.isAbsolute(executable) ? [(() => { try { return fs.realpathSync(executable); } catch { return executable; } })()] : [];
  for (const root of hostCredentialRoots([options.workspace, options.profile, ...launched, ...(lock ? [lock] : [])]))
    if (!hidden.some(parent => isMathPathWithin(parent, root))) hidden.push(root);
  const masks = hidden.filter(root => !hidden.some(parent => parent !== root && isMathPathWithin(parent, root)));
  const args = ['--die-with-parent', '--unshare-pid', '--unshare-ipc', '--new-session', '--cap-drop', 'ALL',
    '--ro-bind', '/', '/', '--proc', '/proc', '--dev', '/dev'];
  if (process.getuid?.() === 0) {
    // The Mathlib supervisor is root only in its FUSE user namespace. Give the
    // writer a non-root UID so Codex can create its own sandbox after we drop
    // capabilities. Linux requires CAP_SETFCAP to map the parent namespace's UID 0.
    args.push('--unshare-user', '--uid', '10001', '--gid', '10001');
  }
  if (infoDescriptor !== undefined) {
    if (!Number.isSafeInteger(infoDescriptor) || infoDescriptor < 3) throw new Error('math_harness_info_descriptor_invalid');
    args.push('--info-fd', String(infoDescriptor));
  }
  for (const root of masks) args.push(...(fs.statSync(root).isDirectory() ? ['--tmpfs', root] : ['--ro-bind', '/dev/null', root]));
  // Resolve the bind source in the host namespace after masking peers in the child namespace.
  args.push(options.readOnlyWorkspace ? '--ro-bind' : '--bind', options.workspace, options.workspace,
    '--bind', options.profile, options.profile);
  if (options.readOnlyWorkspace) args.push('--bind', scratch, scratch);
  if (lock) {
    assertMathCanonicalPath(lock);
    if (!fs.statSync(lock).isFile() || masks.some(root => isMathPathWithin(root, lock)))
      throw new Error('math_harness_lean_lock_invalid');
    args.push('--bind', lock, lock);
  }
  args.push('--chdir', options.workspace, '--', executable, ...arguments_);
  return { command: '/usr/bin/bwrap', args, env,
    isolationReceipt: { schema: 'theorem-os.harness-process.v1', backend: 'bwrap',
      writableDirectories: [options.readOnlyWorkspace ? scratch : options.workspace, options.profile], hiddenRoots: masks,
      pidNamespace: true, network: 'inherited' } as Record<string, unknown> };
}
