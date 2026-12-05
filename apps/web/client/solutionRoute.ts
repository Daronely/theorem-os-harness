import type { WebInspectedTask, WebProofRoute } from '../collaboration';
import { locale, localizeText, t } from '../i18n';
import type { WebRunStatus } from '../shared';
import type { SolutionRoute } from '../solutionRoute';
import { leanTheoremTypeLookup } from './leanTheoremType';
import { buildResearchRoadmap, type ResearchRoadmap } from './researchRoadmap';
import { trajectoryTaskNames, type TrajectoryData, type TrajectoryStep } from './trajectory';

type TaskDetail = Pick<WebInspectedTask, 'id' | 'kind' | 'objective'> & Partial<WebInspectedTask>;
export type RecordedSolutionRouteInput = {
  id: string;
  title?: string;
  data: TrajectoryData;
  steps: readonly TrajectoryStep[];
  status: WebRunStatus;
  taskDetails?: readonly TaskDetail[];
  originalSource?: string;
  problem?: { statement: string; formalStatement: string; assumptions: readonly string[] };
  proofRoutes?: readonly WebProofRoute[];
  coverage?: { sources: 'recorded' | 'partial'; checks: 'recorded' | 'partial' };
  roadmap?: ResearchRoadmap;
};

type ProjectRoute = (input: string, translate: typeof t) => string;
let projectRoute: ProjectRoute | undefined;

export async function loadRecordedSolutionRoute(path = '/browser/workbench.js'): Promise<void> {
  if (projectRoute) return;
  const module: {
    default(): Promise<unknown>;
    build_workbench_solution_route: ProjectRoute;
  } = await import(path);
  await module.default();
  projectRoute = module.build_workbench_solution_route;
}

/** Project the saved trajectory and its evidence into the shared solution route. */
export function recordedSolutionRoute(input: RecordedSolutionRouteInput): SolutionRoute {
  if (!projectRoute) throw new Error('The recorded solution route runtime is unavailable');
  const { data, steps, id, title, taskDetails, problem, proofRoutes, coverage } = input;
  const names = trajectoryTaskNames(data);
  const roadmap = input.roadmap ?? buildResearchRoadmap({ ...input, tasks: names });
  const sourceType = input.originalSource ? leanTheoremTypeLookup(input.originalSource) : undefined;
  const route = {
    id,
    title,
    locale,
    taskDetails,
    problem,
    proofRoutes,
    coverage,
    roadmap,
    names: Object.fromEntries(names),
    targetTypes: Object.fromEntries(data.context.targets.map(target => [target, sourceType?.(target)])),
    targets: data.context.targets,
    plans: [...data.plans.values()],
    deliveries: [...data.deliveries.values()],
    guidance: [...data.guidance.values()],
    steps: steps.map(step => {
      if (step.kind === 'approval' || step.kind === 'notice' || step.kind === 'stop')
        return { ...step, event: { ...step.event, message: localizeText(step.event.message) } };
      return step;
    }),
  };
  return JSON.parse(projectRoute(JSON.stringify(route), t));
}
