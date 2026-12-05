import { localizeText, t } from '../i18n';
import type { WebInspectedTask } from '../collaboration';
import type { WebEvent, WebRunStatus } from '../shared';
import { trajectoryLimits, type TrajectoryDelivery, type TrajectoryPlan, type TrajectoryPlanItem } from '../trajectory';
import { leanTheoremTypeLookup } from './leanTheoremType';
import type { TrajectoryData, TrajectoryOutcome, TrajectoryStep } from './trajectory';

export type RoadmapNode = {
  id: string;
  kind: 'problem' | 'plan' | 'task' | 'guidance' | 'proof' | 'review' | 'evaluation' | 'end';
  status: 'passed' | 'failed' | 'conditional' | 'running' | 'pending' | 'human' | 'muted';
  title: string;
  workerId?: string;
  taskId?: string;
  stepIndexes: number[];
  detail?: string;
  attempts?: { number: number; outcome: TrajectoryOutcome; stepIndex: number }[];
  at?: number;
  taskKind?: WebInspectedTask['kind'];
  theoremName?: string;
  statement?: string;
  type?: string;
  objective?: string;
  guidanceText?: string;
};
export type RoadmapEdge = {
  id: string;
  from: string;
  to: string;
  kind: 'flow' | 'assignment' | 'dependency' | 'guidance' | 'integration';
  active: boolean;
};
export type ResearchRoadmap = { nodes: RoadmapNode[]; edges: RoadmapEdge[]; partial: boolean };
export type ResearchRoadmapInput = {
  data: TrajectoryData;
  steps: readonly TrajectoryStep[];
  status: WebRunStatus;
  tasks: ReadonlyMap<string, string>;
  taskDetails?: readonly Pick<
    WebInspectedTask,
    'id' | 'kind' | 'theorem' | 'type' | 'informalStatement' | 'objective'
  >[];
  originalSource?: string;
};

type BuildRoadmap = (
  input: string,
  translate: (label: string) => string,
  localize: (label: string) => string,
  originalType: (theorem: string) => string | undefined,
) => string;

type Runtime = { build_workbench_research_roadmap: BuildRoadmap };
let workbench: Runtime | undefined;
let loading: Promise<void> | undefined;

function runtime() {
  return workbench ?? (globalThis as typeof globalThis & { theoremosPage?: Runtime }).theoremosPage;
}

export function loadResearchRoadmapRuntime(path = '/browser/workbench.js'): Promise<void> {
  if (runtime()) return Promise.resolve();
  return (loading ??= import(path)
    .then(async (module: Runtime & { default(): Promise<unknown> }) => {
      await module.default();
      workbench = module;
    })
    .catch(error => {
      loading = undefined;
      throw error;
    }));
}

const at = (value: string | number) => (typeof value === 'number' ? value : Date.parse(value));

function taskItem({ id, kind, name, objective, dependsOn, status }: TrajectoryPlanItem) {
  return { id, kind, name, objective, dependsOn, status };
}

function planItem({ observation, at, added, changed, removed, omitted }: TrajectoryPlan) {
  return {
    observation,
    at,
    added: added.map(taskItem),
    changed: changed.map(({ after }) => ({ after: taskItem(after) })),
    removed: removed.map(taskItem),
    omitted,
  };
}

function eventItem({ type, at: time, details }: WebEvent) {
  return {
    type,
    at: at(time),
    details: details && { workerId: details.workerId, taskId: details.taskId, passed: details.passed },
  };
}

function deliveryItem({ kind, status, createdAt, producer, taskId }: TrajectoryDelivery) {
  return { kind, status, createdAt, producer, taskId };
}

function stepItem(step: TrajectoryStep) {
  const { at, kind } = step;
  switch (kind) {
    case 'attempt': {
      const { taskId, workerId, number, outcome, reused, integrated, ref } = step;
      return { kind, at, taskId, workerId, number, outcome, reused, integrated, headline: ref?.check?.headline };
    }
    case 'proof': {
      const { assembled, workerId, outcome } = step;
      return { kind, at, assembled, workerId, outcome };
    }
    case 'recheck':
    case 'edit':
      return {
        kind,
        at,
        plan: kind === 'edit' && step.plan ? planItem(step.plan) : undefined,
        results: step.results.map(({ taskId, passed, conditional, ref }) => ({
          taskId,
          passed,
          conditional,
          at: ref?.check?.at,
          headline: ref?.check?.headline,
        })),
      };
    case 'plan':
      return { kind, at, plan: planItem(step.plan) };
    case 'approval':
      return { kind, at, eventType: step.event.type };
    case 'notice':
      return { kind, at, event: eventItem(step.event) };
    case 'guidance':
      return { kind, at, guidanceId: step.guidance.id };
    case 'delivery':
      return { kind, at, delivery: deliveryItem(step.delivery) };
    case 'evaluation':
      return { kind, at, status: step.status, outcome: step.outcome };
    case 'live':
      return { kind, at, workers: step.workers };
    default:
      return { kind, at };
  }
}

/** Step indexes refer to the caller's original array and open the existing detail reader. */
export function buildResearchRoadmap(input: ResearchRoadmapInput): ResearchRoadmap {
  const native = runtime();
  if (!native) throw new Error('The research roadmap runtime is unavailable');
  const { data, steps, status, tasks, taskDetails, originalSource } = input;
  const originalType = originalSource ? leanTheoremTypeLookup(originalSource) : () => undefined;
  const projection = {
    status,
    tasks: [...tasks],
    taskDetails: taskDetails ?? [],
    workers: data.context.workers,
    plans: [...data.plans.values()].map(planItem),
    steps: steps.map(stepItem),
    deliveries: [...data.deliveries.values()].map(deliveryItem),
    events: data.events.map(eventItem),
    guidance: [...data.guidance.values()].map(({ createdAt, updatedAt, ...guidance }) => ({
      ...guidance,
      createdAt: at(createdAt),
      updatedAt: at(updatedAt),
    })),
    partial:
      Object.values(data.dropped).some(Boolean) ||
      data.versions.size >= trajectoryLimits.versions ||
      [...data.versions.values()].some(version => version.checks.length >= trajectoryLimits.checks),
  };
  return JSON.parse(native.build_workbench_research_roadmap(JSON.stringify(projection), t, localizeText, originalType));
}
