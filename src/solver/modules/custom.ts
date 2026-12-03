import { withHostScheduler, type SolverModules } from './index';
import type { ResearchModulePlan } from './policy';
import { configurableRuntimeModules } from './runtime';

export function configurableSolverModules(
  plan?: ResearchModulePlan,
  coordination: 'cooperative' | 'independent' = 'cooperative',
  workers = 4,
): SolverModules {
  return withHostScheduler(configurableRuntimeModules(plan, coordination, workers), plan?.scheduler ?? 'plan');
}
