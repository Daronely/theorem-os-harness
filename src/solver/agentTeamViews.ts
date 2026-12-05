import type { SolverRunState } from './archive';
import type { AgentTeamTask, AgentTeamWorker } from './agentTeamState';
import { projectAgentTeamBudget } from './agentTeamBudget';
import { buildTokenBudget, type TokenBudget } from './usageBudget';

const WORKERS = 4,
  TASKS = 4,
  REFERENCES = 8;
const TASK_TEXT = 600,
  EVENT_TEXT = 800,
  RESEARCH_TEXT = 2000;

type Activity = NonNullable<AgentTeamWorker['activity']>;

function preview(value: string, limit: number) {
  let index = 0,
    count = 0;
  for (const character of value) {
    if (count++ === limit) return { text: value.slice(0, index), truncated: true };
    index += character.length;
  }
  return { text: value, truncated: false };
}

function taskProjection(task: AgentTeamTask, historyOffset: number) {
  const textTruncated: string[] = [];
  const field = (name: string, value?: string) => {
    if (value === undefined) return undefined;
    const result = preview(value, TASK_TEXT);
    if (result.truncated) textTruncated.push(name);
    return result.text;
  };
  const result = {
    id: task.id,
    sequence: task.sequence,
    historyOffset,
    status: task.status,
    objectiveRevision: task.objectiveRevision ?? 1,
    workKind: task.workKind,
    ...(task.routeId ? { routeId: task.routeId } : {}),
    profileEvidence: task.profileEvidence && {
      skillDigest: task.profileEvidence.skillDigest,
      selected: task.profileEvidence.selected,
      loaded: task.profileEvidence.loaded,
      unresolved: task.profileEvidence.unresolved,
      sourceCount: task.profileEvidence.sources.length,
    },
    objectiveHistoryCount: task.objectiveHistory?.length ?? 0,
    progress: task.progress?.slice(-1).map(item => ({
      ...item,
      summary: field('progress.summary', item.summary),
      nextStep: field('progress.nextStep', item.nextStep),
      knowledgeUses: undefined,
      evidenceRefs: undefined,
    })),
    progressCount: task.progress?.length ?? 0,
    objective: field('objective', task.message),
    summary: field('summary', task.summary),
    error: field('error', task.error),
    createdAt: task.createdAt,
    startedAt: task.startedAt,
    lastStartedAt: task.lastStartedAt,
    pausedAt: task.pausedAt,
    finishedAt: task.finishedAt,
    turns: task.turns,
    budget: task.budget,
    seedCommit: task.seedCommit,
    sourceCommit: task.sourceCommit,
    researchArtifactId: task.researchArtifactId,
    deliveryId: task.deliveryId,
    failedCheck: task.failedCheck && {
      file: task.failedCheck.declaration.file,
      name: task.failedCheck.declaration.name,
      commit: task.failedCheck.commit,
    },
    declarationCount: task.declarations?.length,
    cancelRequested: task.cancelRequested && {
      ...task.cancelRequested,
      reason: field('cancelRequested.reason', task.cancelRequested.reason),
    },
    pauseRequested: task.pauseRequested && {
      ...task.pauseRequested,
      reason: field('pauseRequested.reason', task.pauseRequested.reason),
    },
  };
  return { ...result, ...(textTruncated.length ? { textTruncated } : {}) };
}

function activity(worker: AgentTeamWorker, current: AgentTeamTask | undefined, integrating: boolean): Activity {
  if (worker.writerStopUnconfirmed) return 'stopping';
  if (worker.activity) return worker.activity;
  if (current?.cancelRequested || current?.pauseRequested) return 'stopping';
  if (worker.pendingDelivery || worker.phase === 'checking') return 'checking';
  if (integrating) return 'integrating';
  if (worker.status === 'preparing') return 'preparing';
  if (worker.status === 'running') return 'running';
  if (worker.status === 'paused' || worker.tasks.at(-1)?.status === 'paused') return 'paused';
  return 'idle';
}

function taskBudget(
  state: Readonly<SolverRunState>,
  worker: AgentTeamWorker,
  task: AgentTeamTask,
  budget: TokenBudget,
) {
  const unavailable = Boolean(
    worker.requestUsageAccounting?.receipts?.some(
      receipt => receipt.taskId === task.id && receipt.status === 'missing',
    ) ||
    (task.turns === undefined && task.status !== 'queued' && state.taskUsage?.[task.id] === undefined),
  );
  const projection = projectAgentTeamBudget({
    tokenBudget: budget,
    maxTurns: state.agentTeam?.hostLimits?.maxTurns ?? Infinity,
    turns: state.turns ?? 0,
    task: { id: task.id, budget: task.budget, turns: task.turns },
    taskUsage: state.taskUsage,
    taskUsageUnavailable: unavailable,
  }).task!;
  const tokens = unavailable && state.taskUsage?.[task.id] === undefined ? null : projection.used.tokens;
  const turns = task.turns ?? (task.status === 'queued' ? 0 : null);
  return {
    ...projection.budget,
    used: { tokens, turns },
    remaining: {
      tokens: tokens === null ? null : projection.remaining.tokens,
      turns: turns === null ? null : projection.remaining.turns,
    },
    usageUnavailable: projection.usageUnavailable,
    turnUsageKnown: turns !== null,
  };
}

function workerTaskView(state: Readonly<SolverRunState>, worker: AgentTeamWorker, budget: TokenBudget) {
  const selected = new Set<number>();
  let current: AgentTeamTask | undefined,
    queuedTaskCount = 0;
  for (const [index, task] of worker.tasks.entries()) {
    if (task.status === 'running') {
      current ??= task;
      selected.add(index);
    } else if (task.status === 'queued' && queuedTaskCount++ === 0) selected.add(index);
  }
  let recent = 0;
  for (let index = worker.tasks.length - 1; index >= 0 && selected.size < TASKS && recent < 2; index--) {
    const { status } = worker.tasks[index]!;
    if (status === 'running' || status === 'queued') continue;
    selected.add(index);
    recent++;
  }
  for (let index = worker.tasks.length - 1; index >= 0 && selected.size < TASKS; index--) selected.add(index);
  const tasks = [...selected]
    .sort((left, right) => left - right)
    .slice(-TASKS)
    .map(index => {
      const task = worker.tasks[index]!;
      return {
        ...taskProjection(task, index),
        budget: taskBudget(state, worker, task, budget),
      };
    });
  return { current, tasks, queuedTaskCount };
}

/** A bounded view of historical team state for CLI inspection and the workbench. */
export function agentTeamOverview(state: Readonly<SolverRunState>, tokenBudget: TokenBudget, workerLimit = WORKERS) {
  const team = state.agentTeam;
  const workers = team?.workers ?? [];
  const research = team?.researchState;
  const researchPreview = research && preview(research.summary, RESEARCH_TEXT);
  const refs = team?.researchArtifacts ?? [],
    deliveries = team?.deliveries ?? [],
    adoptions = team?.adoptions ?? [];
  const retiredRoutes = team?.retiredRoutes ?? [];
  const integrating = new Set<string>();
  const selectedAdoptions = new Set<number>();
  for (const [index, item] of adoptions.entries()) {
    if (item.status !== 'queued' && item.status !== 'integrating') continue;
    integrating.add(item.targetId);
    if (selectedAdoptions.size < 4) selectedAdoptions.add(index);
  }
  for (let index = adoptions.length - 1; index >= 0 && selectedAdoptions.size < REFERENCES; index--)
    selectedAdoptions.add(index);
  const rank = (worker: AgentTeamWorker) =>
    worker.status === 'running' || worker.status === 'preparing' || worker.pendingDelivery || integrating.has(worker.id)
      ? 0
      : worker.status === 'stopped'
        ? 2
        : 1;
  const visibleWorkers = workers
    .map((worker, index) => ({ worker, index, rank: rank(worker) }))
    .sort((left, right) => left.rank - right.rank || right.index - left.index)
    .slice(0, workerLimit)
    .sort((left, right) => left.index - right.index)
    .map(({ worker }) => {
      const { current, tasks, queuedTaskCount } = workerTaskView(state, worker, tokenBudget);
      const error = worker.error && preview(worker.error, TASK_TEXT);
      const stopReason = worker.writerStopUnconfirmed && preview(worker.writerStopUnconfirmed.reason, TASK_TEXT);
      const usage = buildTokenBudget(0, [worker]),
        requests = worker.requestUsageAccounting;
      return {
        id: worker.id,
        status: worker.status,
        activity: activity(worker, current, integrating.has(worker.id)),
        turns: worker.turns,
        ...(worker.native
          ? {
              nativeIdentity: {
                threadId: worker.native.threadId,
                agentPath: worker.native.agentPath,
                spawnHistory: worker.native.spawnHistory ?? 'unknown',
              },
            }
          : {}),
        error: error && error.text,
        ...(error && error.truncated ? { errorTruncated: true } : {}),
        lastActivity: worker.lastActivity && {
          at: worker.lastActivity.at,
          event: worker.lastActivity.event,
          itemType: worker.lastActivity.itemType,
        },
        usage: {
          reportedTotalTokens: usage.reportedTotalTokens,
          usageComplete: usage.usageComplete,
          startedRequests: requests?.startedRequests,
          reportedRequests: requests?.reportedRequests,
          pendingRequests: requests?.pendingRequests ?? null,
          pending: Boolean(requests ? requests.pendingRequests : worker.usageAccounting?.pending),
        },
        pendingDelivery: worker.pendingDelivery && {
          taskId: worker.pendingDelivery.taskId,
          commit: worker.pendingDelivery.commit,
          sourceDigest: worker.pendingDelivery.sourceDigest,
          declarationCount: worker.pendingDelivery.declarations.length,
        },
        pendingPeerDeliveries: worker.pendingPeerDeliveries?.slice(-REFERENCES) ?? [],
        pendingPeerDeliveryCount: worker.pendingPeerDeliveries?.length ?? 0,
        deliveryExposures: worker.exposures?.slice(-REFERENCES) ?? [],
        deliveryExposureCount: worker.exposures?.length ?? 0,
        tasks,
        taskCount: worker.tasks.length,
        tasksOmitted: worker.tasks.length - tasks.length,
        queuedTaskCount,
        writerStopUnconfirmed: worker.writerStopUnconfirmed && {
          at: worker.writerStopUnconfirmed.at,
          reason: stopReason!.text,
          ...(stopReason!.truncated ? { reasonTruncated: true } : {}),
        },
      };
    });
  const taskCount = workers.reduce((sum, worker) => sum + worker.tasks.length, 0);
  return {
    workers: visibleWorkers,
    ...(research && {
      researchState: {
        revision: research.revision,
        publishedAt: research.publishedAt,
        summary: researchPreview!.text,
        advisory: true,
        ...(researchPreview!.truncated ? { summaryTruncated: true } : {}),
      },
    }),
    ...(retiredRoutes.length > 0 && {
      retiredRouteCount: retiredRoutes.length,
      retiredRoutes: retiredRoutes.slice(-REFERENCES).map(route => ({
        ...route,
        reason: preview(route.reason, TASK_TEXT).text,
        evidenceRefs: route.evidenceRefs?.slice(0, 4),
      })),
    }),
    completionRequested: team?.completionRequested && {
      at: team.completionRequested.at,
      summary: preview(team.completionRequested.summary, EVENT_TEXT).text,
    },
    ...(team?.landedHelpers?.length
      ? {
          canonicalCommit: team.canonicalCommit,
          landedHelpers: team.landedHelpers
            .slice(-REFERENCES)
            .map(helper => ({ ...helper, type: preview(helper.type, 240).text })),
          landedHelperCount: team.landedHelpers.length,
        }
      : {}),
    researchArtifacts: refs
      .slice(-REFERENCES)
      .map(({ id, agentId, taskId, commit }) => ({ id, agentId, taskId, commit })),
    deliveries: deliveries
      .slice(-REFERENCES)
      .map(({ id, agentId, taskId, kind }) => ({ id, agentId, taskId, ...(kind ? { kind } : {}) })),
    adoptions: [...selectedAdoptions]
      .sort((left, right) => left - right)
      .map(index => {
        const item = adoptions[index]!,
          error = item.error && preview(item.error, TASK_TEXT);
        return {
          id: item.id,
          deliveryId: item.deliveryId,
          targetId: item.targetId,
          status: item.status,
          expectedCommit: item.expectedCommit,
          commit: item.commit,
          error: error && error.text,
          ...(error && error.truncated ? { errorTruncated: true } : {}),
        };
      }),
    budget: {
      ...projectAgentTeamBudget({
        tokenBudget,
        maxTurns: team?.hostLimits?.maxTurns ?? Infinity,
        turns: state.turns,
        leadReserve: team?.leadReserve,
      }),
      turnLimitKnown: Boolean(team?.hostLimits),
    },
    totals: {
      workers: workers.length,
      tasks: taskCount,
      researchArtifacts: refs.length,
      deliveries: deliveries.length,
      adoptions: adoptions.length,
    },
    omissions: {
      workers: workers.length - visibleWorkers.length,
      tasks: taskCount - visibleWorkers.reduce((sum, worker) => sum + worker.tasks.length, 0),
      researchArtifacts: Math.max(0, refs.length - REFERENCES),
      deliveries: Math.max(0, deliveries.length - REFERENCES),
      adoptions: Math.max(0, adoptions.length - REFERENCES),
    },
    retrieval: {
      history: { operation: 'history', offset: 0, limit: 4 },
      task: 'Use history with agentId and the task historyOffset, limit 1. Full objective revisions, progress, profile source identities, summary and error are in history. For a rejected Lean check, failedCheck there identifies the submitted declaration, frozen source, environment and verifier diagnostics. It is not proof evidence.',
      research:
        'History includes the full latest advisory research summary and each task researchArtifactId; use inspect-research for fixed notes.',
      proof:
        'History includes deliveryId. Use inspect for exact checked declarations and evidence; overview omits declaration arrays.',
      omissions:
        'Only selected members, current/next/recent tasks and recent references are shown. Use global history for omitted members and tasks; archived state is retained.',
    },
  };
}
