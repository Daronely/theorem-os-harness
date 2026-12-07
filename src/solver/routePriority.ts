import { describeProofRoutes, type ProofRoute, type RecordedRouteProofStatus } from './proofRoutes';
import { createRecordedTaskSettlement } from './progress';
import type { TaskRecord } from './tasks';

export type ProofRoutePriority = Readonly<{
  routeId: string;
  targetTaskId: string;
  parked: boolean;
  closingStatus: RecordedRouteProofStatus;
  closingEvidence: 'none' | 'checked';
  checkedInputIds: readonly string[];
  blockedInputIds: readonly string[];
  missingInputIds: readonly string[];
  runningInputIds: readonly string[];
  frontierTaskIds: readonly string[];
}>;
export type ProofRoutePriorityOptions = Readonly<{
  environmentDigest?: string;
  proofRoutes?: readonly ProofRoute[];
}>;
type Priority = Pick<
  ProofRoutePriority,
  'parked' | 'closingEvidence' | 'checkedInputIds' | 'blockedInputIds' | 'missingInputIds' | 'runningInputIds'
>;
const neutral: Priority = {
  parked: false,
  closingEvidence: 'none',
  checkedInputIds: [],
  blockedInputIds: [],
  missingInputIds: [],
  runningInputIds: [],
};
const closingRank = { none: 0, checked: 1 };
const routeKey = (route: ProofRoute) =>
  JSON.stringify([route.id, route.targetTaskId, route.prerequisiteTaskIds, route.closingTaskId]);
const compare = (a: Priority, b: Priority) =>
  Number(a.parked) - Number(b.parked) ||
  Number(Boolean(a.blockedInputIds.length || a.missingInputIds.length)) -
    Number(Boolean(b.blockedInputIds.length || b.missingInputIds.length)) ||
  closingRank[b.closingEvidence] - closingRank[a.closingEvidence] ||
  Number(Boolean(b.checkedInputIds.length)) - Number(Boolean(a.checkedInputIds.length)) ||
  Number(Boolean(a.runningInputIds.length)) - Number(Boolean(b.runningInputIds.length));

/** Rank recorded alternatives using their proof and prerequisite evidence. */
export function createProofRoutePriority(tasks: readonly TaskRecord[], options: ProofRoutePriorityOptions = {}) {
  const routes = options.proofRoutes ?? tasks.flatMap(node => node.alternativeRoutes ?? []);
  if (!routes.length)
    return {
      routes: [] as readonly ProofRoutePriority[],
      compareRoutes: (_a: ProofRoute, _b: ProofRoute) => 0,
    };
  const nodes = new Map(tasks.map(node => [node.task.id, node]));
  const descriptions = describeProofRoutes(routes, tasks, options.environmentDigest).routes;
  const { settled } = createRecordedTaskSettlement(tasks, { ...options, includeParkedRoutes: false });
  const byRoute = new Map<string, ProofRoutePriority>();
  const priorities = routes.map((route, index): ProofRoutePriority => {
    const description = descriptions[index]!,
      target = nodes.get(route.targetTaskId),
      closing = nodes.get(route.closingTaskId);
    const checkedInputIds = description.prerequisiteStatuses
      .filter(input => input.status === 'checked' && nodes.get(input.taskId)?.status === 'integrated')
      .map(input => input.taskId);
    const closingChecked = description.closingStatus === 'checked' && closing?.status === 'integrated';
    if (closingChecked) checkedInputIds.push(route.closingTaskId);
    const seen = new Set<string>(),
      blocked = new Set<string>(),
      missing = new Set<string>();
    const running = new Set<string>(),
      frontier = new Set<string>();
    const visit = (id: string) => {
      if (seen.has(id)) return;
      seen.add(id);
      const node = nodes.get(id);
      if (!node) {
        missing.add(id);
        return;
      }
      if (settled(node)) return;
      if (node.status === 'blocked' || node.routeParking?.length || (node.task.status ?? 'active') !== 'active')
        blocked.add(id);
      if (node.status === 'running') running.add(id);
      const open = node.task.dependsOn.filter(input => !settled(nodes.get(input)));
      if (open.length) open.forEach(visit);
      else frontier.add(id);
    };
    [...route.prerequisiteTaskIds, route.closingTaskId].forEach(visit);
    const priority: ProofRoutePriority = {
      routeId: route.id,
      targetTaskId: route.targetTaskId,
      parked: Boolean(target?.parkedRoutes?.[route.id]?.length || target?.routeParking?.length),
      closingStatus: description.closingStatus,
      closingEvidence: closingChecked ? 'checked' : 'none',
      checkedInputIds: [...new Set(checkedInputIds)],
      blockedInputIds: [...blocked],
      missingInputIds: [...missing],
      runningInputIds: [...running],
      frontierTaskIds: [...frontier],
    };
    byRoute.set(routeKey(route), priority);
    return priority;
  });
  return {
    routes: priorities as readonly ProofRoutePriority[],
    compareRoutes: (a: ProofRoute, b: ProofRoute): number =>
      compare(byRoute.get(routeKey(a)) ?? neutral, byRoute.get(routeKey(b)) ?? neutral),
  };
}
