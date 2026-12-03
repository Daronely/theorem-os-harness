import fs from 'node:fs';
import path from 'node:path';
import { bindLeanPackages } from '../math/leanDiagnostics';
import { inspectLeanSource } from '../math/leanSource';
import { canonicalMathJson, mathDigest, readMathFile } from '../math/mathRuntimeIo';
import { assertMathCanonicalPath } from '../math/paths';
import { checkSolverProof } from './modules/evidence';
import { git, solverPathsOutsideOwnership, SolverSourceError, withSolverWorktree, type SolverProblem } from './problem';
import { withoutVerificationCheckpoints } from './verificationCheckpoint';

function readOwned(problem: SolverProblem, project: string) {
  try {
    const files = problem.ownedFiles.map(file => {
      const target = path.join(project, file);
      assertMathCanonicalPath(target);
      const { bytes } = readMathFile(target);
      assertMathCanonicalPath(target);
      return { file, bytes };
    });
    // Match checkSolverProof's ordered owned-source digest, including frozen owned modules.
    const digest = mathDigest(canonicalMathJson(files.map(({ file, bytes }) => [file, mathDigest(bytes)])));
    return { files, digest };
  } catch (error) {
    const code = (error as NodeJS.ErrnoException).code;
    if (code && ['ENOENT', 'ENOTDIR', 'ELOOP'].includes(code)) return;
    if (error instanceof Error && ['math_path_invalid', 'math_runtime_integrity'].includes(error.message)) return;
    throw error;
  }
}

/** Call once before a single-workspace writer turn, then notify after a saved edit.
 * Concurrent notifications share one check and queue the newest version. A digest asks
 * the host to stop writing and run its normal final check against the writer's files.
 */
export function createSavedEditCheck(input: {
  problem: SolverProblem;
  worktree: string;
  env: NodeJS.ProcessEnv;
  signal?: AbortSignal;
  timeoutMs?: number;
}): () => Promise<string | undefined> {
  const { problem, worktree, env, signal, timeoutMs = 180_000 } = input;
  const project = path.join(worktree, problem.projectRelative);
  const seen = new Set<string>();
  const initial = readOwned(problem, project);
  if (initial) seen.add(initial.digest);
  const cleanScope = () =>
    git(worktree, ['rev-list', '--max-count=1', problem.baseCommit, '--not', 'HEAD']) === '' &&
    solverPathsOutsideOwnership(problem, worktree).outside.length === 0;

  let active: Promise<string | undefined> | undefined;
  let queued = false;
  async function checkLatest() {
    while (queued && !signal?.aborted && timeoutMs > 0) {
      queued = false;
      const saved = readOwned(problem, project);
      if (!saved || seen.has(saved.digest) || !cleanScope()) continue;
      seen.add(saved.digest);
      if (
        saved.files.some(({ bytes }) => {
          const { sorryCount, admitCount } = inspectLeanSource(bytes.toString('utf8'));
          return sorryCount > 0 || admitCount > 0;
        })
      )
        continue;

      const deadline = Date.now() + timeoutMs;
      const timer = AbortSignal.timeout(Math.min(Math.ceil(timeoutMs), 2_147_483_647));
      const checking = signal ? AbortSignal.any([signal, timer]) : timer;
      const passed = await withSolverWorktree(worktree, problem.baseCommit, async checkout => {
        const copy = path.join(checkout, problem.projectRelative);
        for (const { file, bytes } of saved.files) {
          const target = path.join(copy, file);
          assertMathCanonicalPath(target);
          fs.writeFileSync(target, bytes);
        }
        const packages = path.join(project, '.lake', 'packages');
        if (fs.existsSync(packages)) bindLeanPackages(copy, packages);
        const remaining = deadline - Date.now();
        if (checking.aborted || remaining <= 0) return false;
        try {
          const check = await withoutVerificationCheckpoints(() =>
            checkSolverProof(problem, checkout, env, checking, undefined, remaining),
          );
          const cleanup = check.verification.results.find(result => result.cleanupError)?.cleanupError;
          if (cleanup) throw new Error(cleanup);
          return check.passed && check.sourceDigest === saved.digest;
        } catch (error) {
          if (error instanceof SolverSourceError || (checking.aborted && error === checking.reason)) return false;
          throw error;
        }
      });
      if (
        passed &&
        !checking.aborted &&
        cleanScope() &&
        readOwned(problem, project)?.digest === saved.digest &&
        Date.now() < deadline
      )
        return saved.digest;
    }
  }
  return () => {
    queued = true;
    // Install the shared promise before starting any work, including synchronous file/Git reads.
    return (active ??= Promise.resolve()
      .then(checkLatest)
      .finally(() => {
        active = undefined;
      }));
  };
}
