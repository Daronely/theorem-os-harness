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
  const pid = info['child-pid'],
    namespace = info['pid-namespace'];
  if (!Number.isSafeInteger(pid) || Number(pid) <= 0 || !Number.isSafeInteger(namespace) || Number(namespace) <= 0)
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

/** Credential stores under the invoking user's home. They stay masked even inside a home path the
 * launch may read; native clients get their own profile through CODEX_HOME, CLAUDE_CONFIG_DIR and XDG. */
export const HOST_CREDENTIAL_PATHS = [
  '.ssh',
  '.gnupg',
  '.password-store',
  '.aws',
  '.azure',
  '.kube',
  '.docker',
  '.config',
  '.claude',
  '.claude.json',
  '.codex/auth.json',
  '.codex/config.toml',
  '.gemini',
  '.grok',
  '.copilot',
  '.cloudflared',
  '.lark-cli',
  '.kaggle',
  '.netrc',
  '.git-credentials',
  '.npmrc',
  '.pypirc',
  '.cargo/credentials',
  '.cargo/credentials.toml',
  '.local/state',
  '.local/share/opencode',
  '.local/share/keyrings',
  '.cache/huggingface/token',
  '.bash_history',
  '.zsh_history',
  '.python_history',
] as const;

/** Extra read-only paths (path-list) a deployment grants harness shells inside a home. */
export const HARNESS_READ_ROOTS_ENV = 'DEEPSCIENTIST_MATH_SANDBOX_READ_ROOTS';
// Settings that name a toolchain, a pinned package cache or their data. File-valued settings grant their directory.
const READ_ROOT_DIRECTORIES = [
  'ELAN_HOME',
  'LAKE_HOME',
  'LEAN_SYSROOT',
  'DEEPSCIENTIST_LEAN_EVAL_ROOT',
  'DEEPSCIENTIST_LEAN_EVAL_TOOLS_ROOT',
  'DEEPSCIENTIST_MATH_RETRIEVAL_CORPUS',
] as const;
const READ_ROOT_FILES = [
  'DEEPSCIENTIST_LEAN_EVAL_TOOL_MANIFEST',
  'DEEPSCIENTIST_MATH_PANTOGRAPH_MANIFEST',
  'DEEPSCIENTIST_MATH_ENV_FILE',
] as const;
const READ_ROOT_LISTS = [
  'PATH',
  'LEAN_PATH',
  'DEEPSCIENTIST_MATH_TRUSTED_CACHE_ROOTS',
  'DEEPSCIENTIST_MATH_TRUSTED_ELAN_ROOTS',
  HARNESS_READ_ROOTS_ENV,
] as const;
const READ_ROOT_DESCRIPTORS = [
  'DEEPSCIENTIST_MATH_PROOF_ENVIRONMENT',
  'DEEPSCIENTIST_MATH_PROOF_ENVIRONMENT_SANDBOX',
] as const;

function hostHomes(): string[] {
  const homes = [os.homedir()];
  try {
    homes.push(os.userInfo().homedir);
  } catch {
    /* no passwd entry */
  }
  return homes;
}

const validHomes = (homes: readonly string[]) => [
  ...new Set(
    homes.filter(home => home && path.isAbsolute(home) && path.resolve(home) !== '/').map(home => path.resolve(home)),
  ),
];
const realOrResolved = (target: string) => {
  try {
    return fs.realpathSync(target);
  } catch {
    return path.resolve(target);
  }
};

/** The lexical path, its real path and every partial resolution, so a path stays reachable by each spelling. */
function pathSpellings(target: string): string[] {
  const resolved = path.resolve(target),
    spellings = new Set([resolved]);
  const parts = resolved.split(path.sep).filter(Boolean);
  for (let index = 1; index <= parts.length; index++) {
    try {
      spellings.add(path.join(fs.realpathSync(path.sep + parts.slice(0, index).join(path.sep)), ...parts.slice(index)));
    } catch {
      break;
    }
  }
  return [...spellings];
}

/** Each path a symlink chain passes through; a masked hop would break the chain even with its target visible. */
function linkHops(target: string): string[] {
  const hops = [path.resolve(target)];
  for (let index = 0; index < 40; index++) {
    const current = hops.at(-1)!;
    try {
      if (!fs.lstatSync(current).isSymbolicLink()) break;
      hops.push(path.resolve(path.dirname(current), fs.readlinkSync(current)));
    } catch {
      break;
    }
  }
  return hops;
}

/** A node package launcher needs its whole package tree, including sibling platform packages. */
function packageTree(file: string): string | undefined {
  const parts = file.split(path.sep),
    index = parts.lastIndexOf('node_modules');
  return index > 0 ? parts.slice(0, index + 1).join(path.sep) : undefined;
}

/** The absolute interpreter a `#!` script names, if any. */
function scriptInterpreter(file: string): string | undefined {
  let descriptor: number | undefined;
  try {
    descriptor = fs.openSync(file, 'r');
    const head = Buffer.alloc(256),
      length = fs.readSync(descriptor, head, 0, head.length, 0);
    const interpreter = /^#!\s*(\S+)/u.exec(head.subarray(0, length).toString('utf8'))?.[1];
    return interpreter && path.isAbsolute(interpreter) ? interpreter : undefined;
  } catch {
    return undefined;
  } finally {
    if (descriptor !== undefined) fs.closeSync(descriptor);
  }
}

/**
 * Metadata of the git worktree a launch directory checks out. The directory is writable by the harness, so
 * its own symlinks and `.git` file never widen the home allowlist: a link target is readable only through a
 * host-declared root. A `.git` file is followed only when its metadata directory, which the harness cannot
 * write, names this checkout back and lies under the shared repository's `worktrees`.
 */
function worktreeMetadata(directory: string): string[] {
  const marker = path.join(directory, '.git');
  try {
    if (!fs.lstatSync(marker).isFile()) return [];
    const gitdir = realOrResolved(
      path.resolve(directory, /^gitdir: (.+)$/mu.exec(fs.readFileSync(marker, 'utf8'))![1]!.trim()),
    );
    if (isMathPathWithin(directory, gitdir)) return [];
    const back = fs.readFileSync(path.join(gitdir, 'gitdir'), 'utf8').trim();
    if (realOrResolved(path.resolve(gitdir, back)) !== realOrResolved(marker)) return [];
    const common = realOrResolved(path.resolve(gitdir, fs.readFileSync(path.join(gitdir, 'commondir'), 'utf8').trim()));
    if (path.dirname(gitdir) !== path.join(common, 'worktrees')) return [];
    return [gitdir, common];
  } catch {
    return []; /* not a worktree checkout */
  }
}

// A granted read root such as an app worktree links its dependencies (`node_modules`) from its top level.
// Only that level is followed: a full scan of a large root would exhaust the link budget.
function rootLinks(root: string): string[] {
  let entries: fs.Dirent[];
  try {
    entries = fs.readdirSync(root, { withFileTypes: true });
  } catch {
    return [];
  }
  return entries
    .filter(entry => entry.isSymbolicLink())
    .flatMap(entry => {
      try {
        const real = fs.realpathSync(path.join(root, entry.name));
        return isMathPathWithin(root, real) ? [] : [real];
      } catch {
        return []; /* dangling */
      }
    });
}

/**
 * Home paths a harness launch may read: its PATH (with the installation prefix of each `bin`), the Lean,
 * cache and tool roots its environment names, the launcher's package, the verified git worktree metadata of its
 * workspace and profile and the targets of top-level symlinks in its extra read roots. Everything else in a home is masked.
 */
export function harnessReadRoots(
  environment: NodeJS.ProcessEnv,
  directories: readonly string[] = [],
  executable?: string,
  extra: readonly string[] = [],
  homes: readonly string[] = hostHomes(),
): string[] {
  const valid = validHomes(homes),
    roots = new Set<string>();
  const add = (value: string | undefined) => {
    if (value && path.isAbsolute(value)) roots.add(path.resolve(value));
  };
  for (const root of extra)
    if (path.isAbsolute(root)) {
      add(root);
      for (const target of rootLinks(root)) add(target);
    }
  for (const key of READ_ROOT_DIRECTORIES) add(environment[key]);
  // Lean tools fall back to the default elan installation.
  if (!environment.ELAN_HOME) for (const home of valid) add(path.join(home, '.elan'));
  for (const key of READ_ROOT_FILES)
    if (environment[key] && path.isAbsolute(environment[key]!)) add(path.dirname(environment[key]!));
  // A home and its `.local` are never an installation prefix, by any spelling or storage copy.
  const personal = new Set(valid.flatMap(home => [home, path.join(home, '.local')].flatMap(pathSpellings)));
  const homeNames = new Set(valid.map(home => path.basename(home)));
  const personalPrefix = (prefix: string) =>
    personal.has(prefix) || path.basename(prefix) === '.local' || homeNames.has(path.basename(prefix));
  // `prefix/bin` and `prefix/bin/<platform>` come with `prefix/lib` and `prefix/share`.
  const addProgramDirectory = (directory: string) => {
    add(directory);
    for (const [bin, prefix] of [
      [directory, path.dirname(directory)],
      [path.dirname(directory), path.dirname(path.dirname(directory))],
    ])
      if (path.basename(bin) === 'bin' && prefix !== '/' && !personalPrefix(prefix)) {
        add(prefix);
        break;
      }
  };
  const uid = process.getuid?.();
  for (const key of READ_ROOT_LISTS)
    for (const entry of (environment[key] ?? '').split(path.delimiter)) {
      if (!entry || !path.isAbsolute(entry)) continue;
      if (key !== 'PATH') {
        add(entry);
        continue;
      }
      addProgramDirectory(path.resolve(entry));
      // A user's own program directory links to installations elsewhere; system directories are already readable.
      try {
        if (uid !== undefined && fs.statSync(entry).uid !== uid) continue;
      } catch {
        continue;
      }
      let names: string[] = [];
      try {
        names = fs.readdirSync(entry);
      } catch {
        /* absent */
      }
      for (const name of names) {
        try {
          const link = path.join(entry, name);
          if (!fs.lstatSync(link).isSymbolicLink()) continue;
          const real = fs.realpathSync(link),
            tree = packageTree(real);
          for (const hop of linkHops(link)) add(hop);
          if (tree) add(tree);
          else addProgramDirectory(path.dirname(real));
        } catch {
          /* dangling */
        }
      }
    }
  // Math-tool wrappers run programs installed beside their runtime directory.
  const tools = environment.DEEPSCIENTIST_MATH_TOOLS_ROOT;
  if (tools && path.isAbsolute(tools)) {
    add(tools);
    add(path.dirname(path.resolve(tools)));
  }
  for (const key of READ_ROOT_DESCRIPTORS) {
    try {
      const descriptor = JSON.parse(environment[key] ?? '') as Record<string, unknown>;
      for (const field of ['rootPath', 'leaseSocket'])
        if (typeof descriptor[field] === 'string') add(descriptor[field]);
    } catch {
      /* absent or not a descriptor */
    }
  }
  const addProgram = (program: string) => {
    const real = realOrResolved(program);
    for (const hop of linkHops(program)) add(hop);
    add(real);
    add(packageTree(real));
    return real;
  };
  if (executable && path.isAbsolute(executable)) {
    // A script launcher needs its `#!` interpreter; `/usr/bin/env` finds one on PATH, which is already readable.
    const interpreter = scriptInterpreter(addProgram(executable));
    if (interpreter) addProgram(interpreter);
  }
  for (const directory of directories) for (const target of worktreeMetadata(directory)) add(target);
  return [...roots].sort();
}

/**
 * Masks everything under `starts` except paths that hold or lie inside `preserve`. A directory that holds
 * a preserved path is masked entry by entry around it. Masking a directory hides its symlinks but not their
 * targets, so a masked directory's symlinked entries are masked at their real paths too. `/` is never
 * masked. The credential layer never masks a path containing a home; the home layer masks a link target
 * outside the homes only when the invoking user owns it, so a link to a system program stays usable.
 */
function maskAround(
  starts: readonly string[],
  preserve: readonly string[],
  homes: readonly string[],
  homeLayer: boolean,
): string[] {
  const roots = new Set<string>(),
    seen = new Set<string>(),
    uid = process.getuid?.();
  const entries = (directory: string) => {
    try {
      return fs.readdirSync(directory);
    } catch {
      return [];
    }
  };
  const cover = (real: string, linked: boolean) => {
    if (seen.has(real)) return;
    seen.add(real);
    if (real === '/' || preserve.some(target => isMathPathWithin(target, real))) return;
    if (!homeLayer && homes.some(home => isMathPathWithin(real, home))) return;
    if (homeLayer && linked && !homes.some(home => isMathPathWithin(home, real))) {
      try {
        if (uid !== undefined && fs.statSync(real).uid !== uid) return;
      } catch {
        return;
      }
    }
    if (preserve.some(target => isMathPathWithin(real, target))) {
      for (const entry of entries(real)) {
        const child = path.join(real, entry);
        try {
          cover(fs.realpathSync(child), linked || fs.lstatSync(child).isSymbolicLink());
        } catch {
          /* vanished */
        }
      }
      return;
    }
    roots.add(real);
    for (const entry of entries(real)) {
      const link = path.join(real, entry);
      try {
        if (fs.lstatSync(link).isSymbolicLink()) cover(fs.realpathSync(link), true);
      } catch {
        /* dangling */
      }
    }
  };
  for (const start of starts)
    try {
      cover(fs.realpathSync(start), false);
    } catch {
      /* absent */
    }
  return [...roots];
}

const outermost = (roots: Iterable<string>) => {
  const unique = [...new Set(roots)];
  return unique.filter(root => !unique.some(parent => parent !== root && isMathPathWithin(parent, root))).sort();
};

/** Existing canonical credential paths. A store that holds a path the launch needs (its workspace,
 * profile or executable) is masked entry by entry around that path; a store inside one stays visible.
 * Nothing that contains a home is ever masked. */
export function hostCredentialRoots(keep: readonly string[], homes: readonly string[] = hostHomes()): string[] {
  const valid = validHomes(homes);
  const preserve = keep.flatMap(pathSpellings);
  return outermost(
    maskAround(
      valid.flatMap(home => HOST_CREDENTIAL_PATHS.map(name => path.join(home, name))),
      preserve,
      valid,
      false,
    ),
  );
}

/**
 * Home allowlist. Every home is masked except paths the launch writes (`keep`) or reads (`read`), so a
 * secret in an unlisted directory stays unreadable. Credential stores are masked even inside `read`.
 */
export function hostPrivateRoots(
  keep: readonly string[],
  read: readonly string[],
  homes: readonly string[] = hostHomes(),
): string[] {
  const valid = validHomes(homes);
  const preserve = [...keep, ...read].flatMap(pathSpellings);
  return outermost([...maskAround(valid, preserve, valid, true), ...hostCredentialRoots(keep, valid)]);
}

/** Native tool permissions do not constrain arbitrary shell children. Both CLI harnesses use this OS contract. */
export function prepareHarnessProcess(
  options: Pick<
    MathAgentOptions,
    | 'workspace'
    | 'profile'
    | 'environment'
    | 'hiddenRoots'
    | 'readableRoots'
    | 'isolatedWorkspaceParent'
    | 'readOnlyWorkspace'
  >,
  executable: string,
  arguments_: readonly string[],
  infoDescriptor?: number,
) {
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
    if (
      workspaceParent !== path.dirname(options.workspace) ||
      workspaceParent === '/' ||
      isMathPathWithin(workspaceParent, options.profile)
    )
      throw new Error('math_harness_workspace_parent_invalid');
  }
  const scratch = path.join(options.workspace, '.scratch');
  const temporary = path.join(scratch, 'tmp');
  assertMathCanonicalPath(temporary);
  fs.mkdirSync(temporary, { recursive: true, mode: 0o700 });
  const env: NodeJS.ProcessEnv = { ...(options.environment ?? process.env), TMPDIR: temporary };
  for (const [key, name] of Object.entries({
    XDG_CONFIG_HOME: 'config',
    XDG_DATA_HOME: 'data',
    XDG_STATE_HOME: 'state',
    XDG_CACHE_HOME: 'cache',
  })) {
    const directory = path.join(options.profile, 'xdg', name);
    assertMathCanonicalPath(directory);
    fs.mkdirSync(directory, { recursive: true, mode: 0o700 });
    env[key] = directory;
  }
  const hidden: string[] = [];
  const socketRoots = ['/run', '/tmp'].filter(
    root => ![options.workspace, options.profile].some(directory => isMathPathWithin(root, directory)),
  );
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
  const launched = path.isAbsolute(executable)
    ? [
        (() => {
          try {
            return fs.realpathSync(executable);
          } catch {
            return executable;
          }
        })(),
      ]
    : [];
  // Home allowlist: only the launch's own directories and the toolchain its environment names stay readable.
  const readable = harnessReadRoots(env, [options.workspace, options.profile], executable, options.readableRoots);
  for (const root of hostPrivateRoots(
    [options.workspace, options.profile, ...launched, ...(lock ? [lock] : [])],
    readable,
  ))
    if (!hidden.some(parent => isMathPathWithin(parent, root))) hidden.push(root);
  const masks = hidden.filter(root => !hidden.some(parent => parent !== root && isMathPathWithin(parent, root)));
  const args = [
    '--die-with-parent',
    '--unshare-pid',
    '--unshare-ipc',
    '--new-session',
    '--cap-drop',
    'ALL',
    '--ro-bind',
    '/',
    '/',
    '--proc',
    '/proc',
    '--dev',
    '/dev',
  ];
  if (process.getuid?.() === 0) {
    // The Mathlib supervisor is root only in its FUSE user namespace. Give the
    // writer a non-root UID so Codex can create its own sandbox after we drop
    // capabilities. Linux requires CAP_SETFCAP to map the parent namespace's UID 0.
    args.push('--unshare-user', '--uid', '10001', '--gid', '10001');
  }
  if (infoDescriptor !== undefined) {
    if (!Number.isSafeInteger(infoDescriptor) || infoDescriptor < 3)
      throw new Error('math_harness_info_descriptor_invalid');
    args.push('--info-fd', String(infoDescriptor));
  }
  for (const root of masks)
    args.push(...(fs.statSync(root).isDirectory() ? ['--tmpfs', root] : ['--ro-bind', '/dev/null', root]));
  // Resolve the bind source in the host namespace after masking peers in the child namespace.
  args.push(
    options.readOnlyWorkspace ? '--ro-bind' : '--bind',
    options.workspace,
    options.workspace,
    '--bind',
    options.profile,
    options.profile,
  );
  if (options.readOnlyWorkspace) args.push('--bind', scratch, scratch);
  if (lock) {
    assertMathCanonicalPath(lock);
    if (!fs.statSync(lock).isFile() || masks.some(root => isMathPathWithin(root, lock)))
      throw new Error('math_harness_lean_lock_invalid');
    args.push('--bind', lock, lock);
  }
  args.push('--chdir', options.workspace, '--', executable, ...arguments_);
  return {
    command: '/usr/bin/bwrap',
    args,
    env,
    isolationReceipt: {
      schema: 'theorem-os.harness-process.v1',
      backend: 'bwrap',
      writableDirectories: [options.readOnlyWorkspace ? scratch : options.workspace, options.profile],
      hiddenRoots: masks,
      homeReadRoots: readable,
      pidNamespace: true,
      network: 'inherited',
    } as Record<string, unknown>,
  };
}
