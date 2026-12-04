import { isFeasibilityReview, taskGroup, type RouteRecord, type TaskRecord } from '../tasks';

export { MAX_RESEARCH_WORKERS } from './moduleIdentity';
export type ResearchRole = 'lead' | 'researcher' | 'prover' | 'engineer' | 'reviewer';
export type ResearchWorker = Readonly<{
  id: string;
  role: ResearchRole;
  worktree: string;
  ownedFiles: readonly string[];
}>;
export function independentFeasibilityWorker(
  node: TaskRecord,
  worker: Pick<ResearchWorker, 'id' | 'role'>,
  tasks: readonly TaskRecord[],
  groups?: readonly RouteRecord[],
): boolean {
  if (!isFeasibilityReview(node.task)) return true;
  if (worker.role === 'lead') return false;
  return node.task.dependsOn.every(id => {
    const input = tasks.find(task => task.task.id === id);
    const engineerId =
      input?.task.kind === 'goal'
        ? groups?.find(group => group.group.id === taskGroup(input.task))?.group.engineerId
        : undefined;
    return input?.assignment?.workerId !== worker.id && input?.task.ownerId !== worker.id && engineerId !== worker.id;
  });
}
