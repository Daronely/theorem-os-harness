import { readyResearchTasks, criticalPathResearchTasks, continuationResearchTasks } from './search';
import { assignSharedResearchTask, researchWorkers, assignResearchReviewer } from './organization';
import {
  configuredRuntimeModules,
  defaultRuntimeConfigurations,
  directRuntimeModules,
  type RuntimeSolverModules,
} from './runtime';
export { solverModuleConfiguration, solverMethodDigest } from './moduleIdentity';

/** Host scheduling hooks for historical component experiments. */
export const directSolverModules = {
  ...directRuntimeModules,
  M3: { ...directRuntimeModules.M3, ready: readyResearchTasks },
  M5: {
    ...directRuntimeModules.M5,
    workers: researchWorkers,
    reviewer: assignResearchReviewer,
    assign: assignSharedResearchTask,
  },
};
defaultRuntimeConfigurations.add(directSolverModules);

export type SolverModules = RuntimeSolverModules & {
  M3: typeof directSolverModules.M3;
  M5: typeof directSolverModules.M5;
};

export function withHostScheduler(modules: RuntimeSolverModules, scheduler: string): SolverModules {
  if (modules === directRuntimeModules) return directSolverModules;
  const ready =
    scheduler === 'critical-path'
      ? criticalPathResearchTasks
      : scheduler === 'continuation'
        ? continuationResearchTasks
        : readyResearchTasks;
  return {
    ...modules,
    M3: { ...modules.M3, ready },
    M5: { ...directSolverModules.M5, ...modules.M5 },
  };
}

export function configuredSolverModules(method: string, scheduler: string): SolverModules {
  return withHostScheduler(configuredRuntimeModules(method, scheduler), scheduler);
}
