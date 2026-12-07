import type { DeliveryRecord } from './deliveries';
import { plannedTaskDependencyIds } from './modules/search';
import { isAdvisoryTask, taskGroup, taskVersion, type CooperativeTask, type TaskRecord } from './tasks';
import type { MathematicalGap, NextCheck } from './mathematicalGapContract';
export { mathematicalGapSchema, type MathematicalGap } from './mathematicalGapContract';
export type MathematicalGapScope = Readonly<{
  problemReceiptDigest: string;
  environmentDigest: string;
  source: CooperativeTask;
  consumer: CooperativeTask;
  dependencies: DeliveryRecord['dependencies'];
}>;
type GapState = { tasks: readonly TaskRecord[]; deliveries?: readonly DeliveryRecord[] };

/** An executable check names an existing declaration; it cannot manufacture a theorem from goal text. */
export function nextCheckExecutionMatchesTask(check: NextCheck, target: CooperativeTask): boolean {
  const execution = check.execution;
  if (!execution) return true;
  if (
    (check.targetTaskId && check.targetTaskId !== target.id) ||
    !target.proofPath ||
    !target.theoremName ||
    isAdvisoryTask(target)
  )
    return false;
  return execution.kind === 'application'
    ? execution.context.file === target.proofPath && execution.context.declaration === target.theoremName
    : execution.taskId === target.id &&
        execution.taskDigest === taskVersion(target) &&
        target.kind === 'lemma' &&
        target.declaration !== 'definition' &&
        !target.conditional &&
        Boolean(target.type?.trim());
}

/** A public source does not publish a private consumer's contract or an executable target's inputs. */
function mathematicalGapVisible(delivery: DeliveryRecord, state: GapState, viewer: CooperativeTask): boolean {
  if (!delivery.mathematicalGap && !delivery.mathematicalGapScope) return true;
  const scope = delivery.mathematicalGapScope;
  if (!scope || !delivery.mathematicalGap) return false;
  const visible = (task: CooperativeTask) => taskGroup(task) === taskGroup(viewer) || task.sharing !== 'group';
  const check = delivery.mathematicalGap.nextCheck;
  if (check?.execution) {
    const targetId =
      check.targetTaskId ??
      (check.execution.kind === 'proof-search'
        ? check.execution.taskId
        : isAdvisoryTask(scope.source)
          ? scope.consumer.id
          : scope.source.id);
    const target = state.tasks.find(node => node.task.id === targetId)?.task;
    if (!target || !visible(target)) return false;
  }
  return [scope.source, scope.consumer].every(
    task => visible(task) && state.tasks.filter(node => node.task.id === task.id).every(node => visible(node.task)),
  );
}

export function bindMathematicalGap(
  gap: MathematicalGap,
  source: CooperativeTask,
  state: GapState,
  identity: { problemReceiptDigest: string; environmentDigest: string },
): MathematicalGapScope {
  const consumer = state.tasks.find(
    node =>
      node.task.kind === 'goal' &&
      node.task.id === gap.consumer.taskId &&
      taskVersion(node.task) === gap.consumer.taskDigest,
  )?.task;
  if (!consumer || (taskGroup(source) !== taskGroup(consumer) && consumer.sharing === 'group'))
    throw new Error('math_delivery_invalid:gap_consumer');
  const check = gap.nextCheck,
    execution = check?.execution;
  const targetId =
    check?.targetTaskId ??
    (execution?.kind === 'proof-search'
      ? execution.taskId
      : execution
        ? isAdvisoryTask(source)
          ? consumer.id
          : source.id
        : undefined);
  if (targetId) {
    const target = state.tasks.find(node => node.task.id === targetId);
    if (
      !target ||
      target.nextCheckId ||
      target.capacityExploration ||
      (taskGroup(source) !== taskGroup(target.task) && target.task.sharing === 'group') ||
      (check && !nextCheckExecutionMatchesTask(check, target.task))
    )
      throw new Error('math_delivery_invalid:gap_next_check_target');
  }
  if (gap.previousDeliveryId) {
    const prior = state.deliveries?.find(item => item.id === gap.previousDeliveryId);
    if (
      !prior?.mathematicalGapScope ||
      prior.mathematicalGapScope.consumer.id !== consumer.id ||
      prior.mathematicalGapScope.problemReceiptDigest !== identity.problemReceiptDigest ||
      !mathematicalGapVisible(prior, state, source)
    )
      throw new Error('math_delivery_invalid:gap_previous');
  }
  const nodes = new Map(state.tasks.map(node => [node.task.id, node]));
  const ids = (node: TaskRecord) => plannedTaskDependencyIds(node, state.tasks);
  const sourceNode = nodes.get(source.id),
    visited = new Set([source.id]);
  const pending = [
    ...(sourceNode?.task === source ? ids(sourceNode) : source.dependsOn),
    ...(targetId ? [targetId] : []),
  ].reverse();
  const dependencies: DeliveryRecord['dependencies'] = [];
  while (pending.length) {
    const id = pending.pop()!;
    if (visited.has(id)) continue;
    visited.add(id);
    const input = nodes.get(id);
    if (!input) throw new Error('math_delivery_invalid:gap_dependency');
    dependencies.push({ taskId: id, taskDigest: taskVersion(input.task) });
    pending.push(...[...ids(input)].reverse());
  }
  return { ...identity, source: structuredClone(source), consumer: structuredClone(consumer), dependencies };
}

/** Retain immutable evidence across revisions; changed inputs make it history, never a current result. */
export function mathematicalGaps(
  state: GapState,
  identity: { problemReceiptDigest: string; environmentDigest: string },
) {
  const nodes = new Map(state.tasks.map(node => [node.task.id, node.task]));
  return (state.deliveries ?? []).flatMap(delivery => {
    const gap = delivery.mathematicalGap,
      scope = delivery.mathematicalGapScope;
    if (
      !gap ||
      !scope ||
      scope.problemReceiptDigest !== identity.problemReceiptDigest ||
      delivery.taskDigest !== taskVersion(scope.source) ||
      gap.consumer.taskDigest !== taskVersion(scope.consumer)
    )
      return [];
    const current =
      scope.environmentDigest === identity.environmentDigest &&
      delivery.status !== 'superseded' &&
      [scope.source, scope.consumer].every(
        task => nodes.has(task.id) && taskVersion(nodes.get(task.id)!) === taskVersion(task),
      ) &&
      scope.dependencies.every(
        input => nodes.has(input.taskId) && taskVersion(nodes.get(input.taskId)!) === input.taskDigest,
      );
    return [
      {
        deliveryId: delivery.id,
        ...gap,
        scope,
        scopeStatus: current ? ('current-contracts' as const) : ('historical-scope' as const),
        evidence: 'model-reported-advisory' as const,
        evidenceRefs: delivery.evidenceRefs,
        findingDigest: delivery.findingDigest,
        commit: delivery.commit,
        createdAt: delivery.createdAt,
      },
    ];
  });
}
