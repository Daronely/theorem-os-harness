import { createCodexMathSession } from '../../runtime/codexSession';
import { checkTaskProof } from '../cooperativeProof';
import { prepareLibraryApplication } from '../libraryApplication';
import { assembleFamilyTask, closeTaskByTactics } from '../tacticBattery';
import { buildResearchContext, buildStatementReviewContext } from './context';
import { checkSolverProof } from './evidence';
import { executeResearch } from './execution';
import {
  configuredResearchModuleIdentity,
  configuredSolverModuleIdentity,
  directSolverModuleIdentity,
  type SolverModuleIdentity,
} from './moduleIdentity';
import type { ResearchModulePlan } from './policy';
import { planResearchRetry, selectResearchAction } from './search';

const { id, versions } = directSolverModuleIdentity;

export const directRuntimeModules = {
  id,
  M1: { version: versions.M1!, open: createCodexMathSession, execute: executeResearch },
  M2: {
    version: versions.M2!,
    check: checkSolverProof,
    checkTask: checkTaskProof,
    closeTask: closeTaskByTactics,
    assembleFamily: assembleFamilyTask,
    applyLibrary: prepareLibraryApplication,
  },
  M3: { version: versions.M3!, select: selectResearchAction, retry: planResearchRetry },
  M4: { version: versions.M4!, build: buildResearchContext, statement: buildStatementReviewContext },
  // Preserve the organization version used by saved method digests.
  M5: { version: versions.M5! },
};

export type RuntimeSolverModules = Omit<typeof directRuntimeModules, 'M2' | 'M4'> & {
  M2: Pick<typeof directRuntimeModules.M2, 'version' | 'check'> &
    Partial<Omit<typeof directRuntimeModules.M2, 'version' | 'check'>> & {
      /** Offline replay can elaborate its frozen sources directly from the base commit. */
      checkPreparedSources?: (
        commit: string,
        input: Parameters<typeof import('../../math/leanDiagnostics').runLeanDiagnostics>[0],
      ) => Promise<{
        exitCode: number | null;
        timedOut: boolean;
        stdout: string;
        stderr: string;
        messages?: { file?: string; message: string }[];
      }>;
    };
  M4: typeof directRuntimeModules.M4 & { tools?: string };
};

/** Only default module objects qualify for backfilling a missing historical method digest. */
export const defaultRuntimeConfigurations = new WeakSet<RuntimeSolverModules>([directRuntimeModules]);

function versionedRuntimeModules(identity: SolverModuleIdentity): RuntimeSolverModules {
  const base = directRuntimeModules;
  if (identity === directSolverModuleIdentity) return base;
  const { id, versions } = identity;
  return {
    ...base,
    id,
    M1: versions.M1 === base.M1.version ? base.M1 : { ...base.M1, version: versions.M1! },
    M3: { ...base.M3, version: versions.M3! },
    M4: versions.M4 === base.M4.version ? base.M4 : { ...base.M4, version: versions.M4! },
    M5: { version: versions.M5! },
  };
}

export function configuredRuntimeModules(method: string, scheduler: string): RuntimeSolverModules {
  return versionedRuntimeModules(configuredSolverModuleIdentity(method, scheduler));
}

export function configurableRuntimeModules(
  plan?: ResearchModulePlan,
  coordination: 'cooperative' | 'independent' = 'cooperative',
  workers = 4,
): RuntimeSolverModules {
  const {
    identity,
    plan: configuration,
    rules,
    customized,
  } = configuredResearchModuleIdentity(plan, coordination, workers);
  const base = versionedRuntimeModules(identity);
  if (!customized || !configuration) return base;
  return {
    ...base,
    M4: {
      ...base.M4,
      build: (problem, state, access) => {
        const applied = rules.filter(module => module.slot !== 'M5' || Boolean(state.cooperation));
        const context = base.M4.build(problem, state, {
          ...access,
          customModuleRules: applied,
          ...(configuration.context === 'essential' ? { maxOptionalContextBytes: 0 } : {}),
        });
        if (context.manifest)
          for (const module of applied)
            console.log(
              JSON.stringify({
                event: 'custom_module_applied',
                at: Date.now(),
                moduleId: module.id,
                slot: module.slot,
                mode: module.mode,
              }),
            );
        return context;
      },
    },
  };
}
