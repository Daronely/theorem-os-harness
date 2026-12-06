import fs from 'node:fs';
import path from 'node:path';
import { assertMathCanonicalPath, isMathPathWithin } from '../math/paths';
import { readMathText, writeMathJsonDurable } from '../math/mathRuntimeIo';
import { nativeProcess } from '../math/nativeProcess';
import { solverSourceConstraints, type SolverProblem } from './problem';

const WORKER_PROJECT_FILE = '.scratch/worker-project.json';

export function defaultWorkerWorktree(cwd = process.cwd()): string | undefined {
  return fs.existsSync(path.join(cwd, WORKER_PROJECT_FILE)) ? cwd : undefined;
}

export function normalizeWorkerProjectFile(worktreeRoot: string, projectRoot: string, file: string): string {
  const worktree = fs.realpathSync(worktreeRoot);
  const project = fs.realpathSync(projectRoot);
  if (worktree === project || !isMathPathWithin(worktree, project)) return file;
  const prefix = path.relative(worktree, project).split(path.sep).join('/') + '/';
  return file.startsWith(prefix) && !fs.existsSync(path.join(project, file)) ? file.slice(prefix.length) : file;
}

export class WorkerProjectArgumentError extends Error {
  readonly code = 'math_worktree_root_required';
  constructor(
    readonly actualRoot: string,
    readonly worktreeRoot: string,
    readonly projectRoot: string,
  ) {
    super(`Expected the worker worktree root ${worktreeRoot}; received its subdirectory ${actualRoot}.`);
    this.name = 'WorkerProjectArgumentError';
  }
}

function resolveWorkerProject(worktree: string, relative: unknown): string {
  if (typeof relative !== 'string' || path.isAbsolute(relative)) throw new Error('math_worker_project_missing');
  const project = path.resolve(worktree, relative);
  if (!isMathPathWithin(worktree, project)) throw new Error('math_worker_project_outside_worktree');
  assertMathCanonicalPath(project);
  if (!fs.statSync(project).isDirectory()) throw new Error('math_worker_project_missing');
  return project;
}

/** Advisory project location shared by skill/team and cooperative tool entry points. */
export function writeWorkerProject(worktreeRoot: string, projectRelative: string): void {
  const worktree = fs.realpathSync(worktreeRoot);
  resolveWorkerProject(worktree, projectRelative);
  const file = path.join(worktree, WORKER_PROJECT_FILE);
  assertMathCanonicalPath(file);
  fs.mkdirSync(path.dirname(file), { recursive: true, mode: 0o700 });
  writeMathJsonDurable(file, { schema: 'theorem-os.worker-project.v1', projectRelative }, 0o400);
}

export function prepareWorkerProject(worktree: string, problem: SolverProblem): string {
  if (nativeProcess) return nativeProcess.prepareWorkerProject(worktree, problem);
  const project = resolveWorkerProject(worktree, problem.projectRelative);
  fs.mkdirSync(path.join(project, '.lake'), { recursive: true });
  writeWorkerProject(worktree, problem.projectRelative);
  writeMathJsonDurable(path.join(project, '.lake/source-constraints.json'), solverSourceConstraints(problem), 0o400);
  return project;
}

/** Worker sessions start at the worktree root; Lean projects may be nested. */
export function currentWorkerProject(worktreeRoot: string, { allowLegacy = true } = {}): string {
  const worktree = fs.realpathSync(worktreeRoot),
    metadata = path.join(worktree, WORKER_PROJECT_FILE);
  assertMathCanonicalPath(metadata);
  if (fs.existsSync(metadata)) {
    const context = JSON.parse(readMathText(metadata, 16_000));
    if (context.schema !== 'theorem-os.worker-project.v1') throw new Error('math_worker_project_invalid');
    return resolveWorkerProject(worktree, context.projectRelative);
  }
  // Older cooperative runs predate the common project locator.
  const legacy = allowLegacy ? path.join(worktree, 'COOPERATION.json') : undefined;
  if (legacy) assertMathCanonicalPath(legacy);
  if (!legacy || !fs.existsSync(legacy)) {
    // A nested Lean project is a common CLI coordinate mistake. Only offer an
    // ancestor backed by valid metadata; damage to this root remains an error.
    for (let parent = path.dirname(worktree); parent !== path.dirname(parent); parent = path.dirname(parent)) {
      const metadata = path.join(parent, WORKER_PROJECT_FILE);
      if (!fs.existsSync(metadata) && !(allowLegacy && fs.existsSync(path.join(parent, 'COOPERATION.json')))) continue;
      let project: string;
      try {
        project = currentWorkerProject(parent, { allowLegacy });
      } catch {
        break;
      }
      if (isMathPathWithin(project, worktree)) throw new WorkerProjectArgumentError(worktree, parent, project);
      break;
    }
  }
  if (!legacy) throw new Error('Expected .scratch/worker-project.json in the worker worktree root.');
  const context = JSON.parse(readMathText(legacy, 32_000_000));
  return resolveWorkerProject(worktree, context.researchDelivery?.projectRelative);
}
