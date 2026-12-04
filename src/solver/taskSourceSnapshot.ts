import type { nativeProcess } from '../math/nativeProcess';
import { canonicalMathJson } from '../math/mathRuntimeIo';
import { committedSource, type SolverProblem } from './problem';
import type { ProjectionDeclaration, ProjectionDependencyHint } from './projectionDependencyHints';
import { assertTaskTypeContract } from './taskTypeContract';
import type { CooperativeTask } from './tasks';

export type SourceObservation = {
  hints: readonly ProjectionDependencyHint[];
  context: readonly ProjectionDeclaration[];
  closure: readonly ProjectionDeclaration[];
};
export type SourceRequest = {
  task: CooperativeTask;
  retained: readonly string[];
  conditions: readonly CooperativeTask[];
  compact?: boolean;
  preserved?: readonly { file: string; name: string }[];
};

export function nativeTaskSourceProjector(
  Snapshot: NonNullable<typeof nativeProcess>['TaskSourceSnapshot'],
  problem: SolverProblem,
  worktree: string,
  commit: string,
  sources: Map<string, string>,
  options: Pick<SourceRequest, 'compact' | 'preserved'>,
) {
  const { projectRelative, receiptDigest, targets, trustedFiles, declarations, sourceImports, frozenFiles } = problem;
  const snapshot = new Snapshot(
    { projectRelative, receiptDigest, targets, trustedFiles, declarations, sourceImports, frozenFiles },
    commit,
    [...sources],
  );
  const originals = new Map<string, string>();
  const base = (task: CooperativeTask, conditions: readonly CooperativeTask[]) => {
    assertTaskTypeContract(task);
    conditions.forEach(assertTaskTypeContract);
    if (!snapshot.needsBase(task)) return;
    const file = task.proofPath!;
    if (!originals.has(file))
      originals.set(file, committedSource(worktree, problem.baseCommit, `${projectRelative}/${file}`));
    return originals.get(file);
  };
  const observations = new Map<string, SourceObservation>();
  const observe = (task: CooperativeTask, retained: readonly string[], conditions: readonly CooperativeTask[]) => {
    const key = canonicalMathJson({ task, retained, conditions });
    let found = observations.get(key);
    if (!found) {
      found = snapshot.project({ task, retained, conditions, observe: true }, base(task, conditions));
      observations.set(key, found);
    }
    return found;
  };
  return Object.assign(
    (task: CooperativeTask, retained: readonly string[], conditions: readonly CooperativeTask[] = []) =>
      new Map(
        Object.entries(
          snapshot.project({ task, retained, conditions, ...options, observe: false }, base(task, conditions)),
        ),
      ),
    {
      dependencyHints(task: CooperativeTask, retained: readonly string[], conditions: readonly CooperativeTask[] = []) {
        return structuredClone(observe(task, retained, conditions).hints);
      },
      possibleContextGoals(
        task: CooperativeTask,
        retained: readonly string[],
        conditions: readonly CooperativeTask[] = [],
      ) {
        return structuredClone(observe(task, retained, conditions).context);
      },
      helperClosure(task: CooperativeTask) {
        return structuredClone(observe(task, [], []).closure);
      },
      expectedType(task: CooperativeTask, conditions: readonly CooperativeTask[]) {
        return snapshot.expected(task, conditions) ?? undefined;
      },
    },
  );
}
