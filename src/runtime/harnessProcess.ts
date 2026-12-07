import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { assertMathCanonicalPath, isMathPathWithin, outermostMathPaths } from '../math/paths';
import type { MathAgentOptions } from './agentSession';
export {
  confirmHarnessProcessStopped,
  readHarnessProcessIdentity,
  type HarnessProcessIdentity,
} from '../math/mathProcessIdentity';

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
      const directory = path.resolve(entry);
      addProgramDirectory(directory);
      // Worker shims live inside the bound checkout. Worker-created sibling links grant no host reads.
      if (directories.some(workspace => directory === path.resolve(workspace, '.scratch', 'bin'))) continue;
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
  boundary?: string,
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
    if (boundary && !isMathPathWithin(boundary, real)) return;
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

/** Existing canonical credential paths. A store that holds a path the launch needs (its workspace,
 * profile or executable) is masked entry by entry around that path; a store inside one stays visible.
 * Nothing that contains a home is ever masked. */
export function hostCredentialRoots(keep: readonly string[], homes: readonly string[] = hostHomes()): string[] {
  const valid = validHomes(homes);
  const preserve = keep.flatMap(pathSpellings);
  return outermostMathPaths(
    maskAround(
      valid.flatMap(home => HOST_CREDENTIAL_PATHS.map(name => path.join(home, name))),
      preserve,
      valid,
      false,
    ),
  ).sort();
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
  return outermostMathPaths([...maskAround(valid, preserve, valid, true), ...hostCredentialRoots(keep, valid)]).sort();
}

/** Keep explicit launch paths reachable while hiding siblings in the host's socket directories. */
export function hostSocketRoots(keep: readonly string[]): string[] {
  const preserve = keep.flatMap(pathSpellings);
  return ['/run', '/tmp'].flatMap(root => {
    const inside = preserve.filter(target => target !== root && isMathPathWithin(root, target));
    return inside.length ? maskAround([root], inside, [], false, root) : [root];
  });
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
    | 'privateRunRoot'
    | 'readOnlyWorkspace'
  > & { privateRunReadFiles?: readonly string[]; readOnlyFiles?: readonly string[] },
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
  const privateRunRoot = options.privateRunRoot;
  if (privateRunRoot !== undefined) {
    assertMathCanonicalPath(privateRunRoot);
    if (
      privateRunRoot === '/' ||
      [options.workspace, options.profile].some(
        directory => directory === privateRunRoot || !isMathPathWithin(privateRunRoot, directory),
      )
    )
      throw new Error('math_harness_private_run_root_invalid');
  }
  const privateRunReadFiles = [...new Set(options.privateRunReadFiles)].filter(
    file => privateRunRoot !== undefined && isMathPathWithin(privateRunRoot, file) && !beneathBind(file),
  );
  for (const file of privateRunReadFiles) {
    assertMathCanonicalPath(file);
    if (!fs.statSync(file).isFile()) throw new Error('math_harness_private_run_file_invalid');
  }
  const readOnlyFiles = [...new Set(options.readOnlyFiles)].filter(
    file => !beneathBind(file) && !privateRunReadFiles.includes(file),
  );
  for (const file of readOnlyFiles) {
    try {
      assertMathCanonicalPath(file);
      if (fs.statSync(file).isFile()) continue;
    } catch {
      // Reject missing, inaccessible or noncanonical paths as well.
    }
    throw new Error('math_harness_read_only_file_invalid');
  }
  const boundReadFiles = [...privateRunReadFiles, ...readOnlyFiles];
  function beneathBind(root: string) {
    return [options.workspace, options.profile].some(
      directory => directory !== root && isMathPathWithin(directory, root),
    );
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
  const lock = env.DEEPSCIENTIST_MATH_LEAN_LOCK;
  const readable = harnessReadRoots(env, [options.workspace, options.profile], executable, options.readableRoots);
  const socketRoots = hostSocketRoots([
    options.workspace,
    options.profile,
    ...boundReadFiles,
    ...readable,
    ...(lock ? [lock] : []),
  ]);
  for (const root of [...socketRoots, ...(options.hiddenRoots ?? [])]) {
    assertMathCanonicalPath(root);
    if ([options.workspace, options.profile, ...boundReadFiles].some(directory => isMathPathWithin(root, directory)))
      throw new Error('math_harness_hidden_root_conflict');
    if (privateRunRoot && isMathPathWithin(privateRunRoot, root) && !beneathBind(root)) {
      if (lock && isMathPathWithin(root, lock)) throw new Error('math_harness_lean_lock_invalid');
      continue;
    }
    // Mask the existing parent when the protected path has not been created yet.
    // The mount namespace can then never expose a later host-side creation there.
    let mask = root;
    while (!fs.existsSync(mask)) mask = path.dirname(mask);
    if (mask === '/' || [options.workspace, options.profile].some(directory => isMathPathWithin(mask, directory)))
      throw new Error('math_harness_hidden_root_conflict');
    if (!hidden.some(parent => isMathPathWithin(parent, mask))) hidden.push(mask);
  }
  if (workspaceParent) hidden.push(workspaceParent);
  if (privateRunRoot) hidden.push(privateRunRoot);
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
  for (const root of hostPrivateRoots(
    [options.workspace, options.profile, ...boundReadFiles, ...launched, ...(lock ? [lock] : [])],
    readable,
  ))
    if (!hidden.some(parent => isMathPathWithin(parent, root))) hidden.push(root);
  // A subsequent workspace bind reopens paths beneath a masked workspace parent.
  // Keep masks inside that bind even when the parent was also masked.
  const outsideMasks = outermostMathPaths(hidden.filter(root => !beneathBind(root)));
  const insideMasks = outermostMathPaths(hidden.filter(beneathBind));
  const masks = [...outsideMasks, ...insideMasks];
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
  const mountMasks = (paths: readonly string[]) => {
    for (const root of paths)
      args.push(...(fs.statSync(root).isDirectory() ? ['--tmpfs', root] : ['--ro-bind', '/dev/null', root]));
  };
  mountMasks(outsideMasks);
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
  for (const file of boundReadFiles) args.push('--ro-bind', file, file);
  mountMasks(insideMasks);
  if (lock) {
    assertMathCanonicalPath(lock);
    if (!fs.statSync(lock).isFile() || masks.some(root => root !== privateRunRoot && isMathPathWithin(root, lock)))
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
      ...(readOnlyFiles.length ? { readOnlyFiles } : {}),
      ...(privateRunRoot
        ? {
            privateRun: {
              root: privateRunRoot,
              workspace: options.workspace,
              profile: options.profile,
              readOnlyFiles: privateRunReadFiles,
              ...(lock && isMathPathWithin(privateRunRoot, lock) ? { writableLeanLock: lock } : {}),
            },
          }
        : {}),
      homeReadRoots: readable,
      pidNamespace: true,
      network: 'inherited',
    } as Record<string, unknown>,
  };
}
