import fs from 'node:fs';
import path from 'node:path';

export const isMathPathWithin = (root: string, target: string): boolean => {
  const relative = path.relative(root, target);
  return relative === '' || (!path.isAbsolute(relative) && relative !== '..' && !relative.startsWith(`..${path.sep}`));
};

/** Outermost permission roots, retaining input order and spelling. */
export function outermostMathPaths(roots: readonly string[]): string[] {
  const unique = [...new Set(roots)];
  // The Linux worker uses POSIX paths. Preserve Node's drive, UNC and case rules on Windows.
  if (path.sep !== '/')
    return unique.filter(root => !unique.some(parent => parent !== root && isMathPathWithin(parent, root)));
  const byAbsolute = new Map<string, string | null>();
  for (const root of unique) {
    const absolute = path.resolve(root);
    // Different spellings for the same path cover each other under isMathPathWithin.
    byAbsolute.set(absolute, byAbsolute.has(absolute) ? null : root);
  }
  const hasAncestor = (absolute: string) => {
    let ancestor = absolute;
    while (ancestor !== '/') {
      ancestor = path.dirname(ancestor);
      if (byAbsolute.has(ancestor)) return true;
    }
    return false;
  };
  const result: string[] = [];
  for (const [absolute, root] of byAbsolute) {
    if (root !== null && !hasAncestor(absolute)) result.push(root);
  }
  return result;
}

/**
 * A POSIX repository-relative path with no NUL, drive letter, absolute root or empty, `.` or `..` segment, else
 * undefined. `normalize` first turns backslashes into slashes and drops one leading `./`; otherwise both are rejected.
 */
export function repositoryRelativePath(value: string, normalize = false): string | undefined {
  const relative = normalize ? value.replaceAll('\\', '/').replace(/^\.\//u, '') : value;
  if (
    !relative ||
    /[\0\\]/u.test(relative) ||
    relative.startsWith('/') ||
    /^[A-Za-z]:/u.test(relative) ||
    relative.split('/').some(part => !part || part === '.' || part === '..')
  )
    return undefined;
  return relative;
}

export function assertMathCanonicalPath(target: string): void {
  if (!path.isAbsolute(target) || path.resolve(target) !== target) throw new Error('math_path_invalid');
  let current = target;
  while (!fs.existsSync(current)) {
    try {
      if (fs.lstatSync(current).isSymbolicLink()) throw new Error('math_path_invalid');
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code !== 'ENOENT') throw error;
    }
    const parent = path.dirname(current);
    if (parent === current) throw new Error('math_path_invalid');
    current = parent;
  }
  if (fs.realpathSync(current) !== current) throw new Error('math_path_invalid');
}
