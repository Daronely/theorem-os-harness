import { z } from 'zod';
import type { CooperativeTask, TaskRecord } from './tasks';

export const portfolioRouteIdSchema = z.string().regex(/^[A-Za-z0-9_-]{1,64}$/u);
export const retiredRouteSchema = z
  .object({
    routeId: portfolioRouteIdSchema,
    reason: z.string().trim().min(1).max(3000),
    evidenceRefs: z.array(z.string().trim().min(1).max(1000)).max(16).optional(),
    retiredAt: z.number().int().nonnegative(),
    source: z.enum(['portfolio', 'lead']),
  })
  .strict();
export type RetiredRoute = z.infer<typeof retiredRouteSchema>;

type ReopenCondition =
  { kind: 'contract-changed' } | { kind: 'environment-changed' } | { kind: 'dependency-checked'; taskId: string };
export class RouteBlockerValidationError extends Error {
  readonly issues: readonly { path: string; message: string }[];
  constructor(path: string, message: string) {
    super('math_route_blocker_invalid: ' + path + ': ' + message);
    this.name = 'RouteBlockerValidationError';
    this.issues = [{ path, message }];
  }
}
export type BlockerBasis = {
  contractDigest: string;
  environmentDigest: string;
  dependencies: Record<string, { contractDigest: string; evidenceDigest?: string }>;
};
export type RouteBlocker = {
  id: string;
  taskId: string;
  groupId: string;
  taskDigest: string;
  routeId?: string;
  mechanism: string;
  scope: string;
  evidenceStatus: 'advisory';
  evidenceRefs: readonly string[];
  reopenOn: readonly ReopenCondition[];
  basis: BlockerBasis;
  fingerprint: string;
  count: number;
  status: 'open' | 'parked' | 'reopened' | 'superseded';
  createdAt: number;
  updatedAt: number;
  reopenedReason?: string;
};

/** A saved report can request reconsideration only within its declared dependency cone. */
function routeBlockerDependencies(task: CooperativeTask, tasks: readonly TaskRecord[]): Set<string> {
  const nodes = new Map(tasks.map(node => [node.task.id, node]));
  const routeId = tasks.find(node => node.task.id === task.id)?.assignment?.routeId;
  const route = nodes.get(task.id)?.alternativeRoutes?.find(route => route.id === routeId);
  const dependencies = new Set<string>();
  const visit = (id: string) => {
    if (dependencies.has(id)) return;
    dependencies.add(id);
    nodes.get(id)?.task.dependsOn.forEach(visit);
  };
  [...task.dependsOn, ...(route ? [...route.prerequisiteTaskIds, route.closingTaskId] : [])].forEach(visit);
  return dependencies;
}

export function validateBlockerProposals(value: unknown, task: CooperativeTask, tasks: readonly TaskRecord[]): void {
  if (value === undefined) return;
  if (!Array.isArray(value) || value.length > 16)
    throw new RouteBlockerValidationError('blockers', 'Provide an array of at most 16 local obstruction reports.');
  const local = routeBlockerDependencies(task, tasks);
  value.forEach((item, index) => {
    const field = `blockers[${index}]`;
    if (!item || typeof item.mechanism !== 'string' || !item.mechanism.trim() || item.mechanism.length > 500)
      throw new RouteBlockerValidationError(
        field + '.mechanism',
        'Provide a nonempty mechanism string of at most 500 characters.',
      );
    if (typeof item.scope !== 'string' || !item.scope.trim() || item.scope.length > 2000)
      throw new RouteBlockerValidationError(
        field + '.scope',
        'Provide a nonempty local inference scope of at most 2000 characters.',
      );
    if (
      item.blockerId !== undefined &&
      (typeof item.blockerId !== 'string' || !/^blocker_[a-f0-9]{24}$/u.test(item.blockerId))
    )
      throw new RouteBlockerValidationError(
        field + '.blockerId',
        'Use an existing blocker_ ID with 24 lowercase hexadecimal characters, or omit blockerId for a new obstruction.',
      );
    if (item.evidenceRefs !== undefined) {
      if (!Array.isArray(item.evidenceRefs) || item.evidenceRefs.length > 32)
        throw new RouteBlockerValidationError(
          field + '.evidenceRefs',
          'Provide an array of at most 32 evidence reference strings.',
        );
      item.evidenceRefs.forEach((ref: unknown, refIndex: number) => {
        if (typeof ref !== 'string' || ref.length > 2000)
          throw new RouteBlockerValidationError(
            `${field}.evidenceRefs[${refIndex}]`,
            'Provide an evidence reference string of at most 2000 characters.',
          );
      });
    }
    if (item.reopenOn !== undefined) {
      if (!Array.isArray(item.reopenOn) || !item.reopenOn.length || item.reopenOn.length > 64)
        throw new RouteBlockerValidationError(
          field + '.reopenOn',
          'Provide 1 to 64 reopening conditions, or omit reopenOn for host defaults.',
        );
      item.reopenOn.forEach((condition: any, conditionIndex: number) => {
        const target = `${field}.reopenOn[${conditionIndex}]`;
        if (!condition || !['contract-changed', 'environment-changed', 'dependency-checked'].includes(condition.kind))
          throw new RouteBlockerValidationError(
            target + '.kind',
            'Use contract-changed, environment-changed, or dependency-checked.',
          );
        if (condition.kind !== 'dependency-checked') return;
        if (typeof condition.taskId !== 'string')
          throw new RouteBlockerValidationError(
            target + '.taskId',
            "Provide a string taskId from this task's declared dependency cone.",
          );
        if (!local.has(condition.taskId)) {
          const allowed = [...local].sort();
          throw new RouteBlockerValidationError(
            target + '.taskId',
            `Task ${JSON.stringify(condition.taskId)} is outside the declared dependency cone of task ${JSON.stringify(task.id)}. ` +
              (allowed.length
                ? `Allowed dependency taskIds: ${JSON.stringify(allowed)}. `
                : 'This task has no declared dependencies for dependency-checked. ') +
              'Remove this condition, use an allowed dependency, or omit reopenOn for host defaults.',
          );
        }
      });
    }
  });
}
