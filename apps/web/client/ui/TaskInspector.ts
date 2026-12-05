import type { WebObservation } from '../../collaboration';
import { localizeText, t } from '../../i18n';

export type TaskInspectorProps =
  | { mode: 'empty' }
  | { mode: 'missing'; id: string; version: string; hasCurrent: boolean }
  | {
      mode: 'task';
      task: {
        id: string;
        version: string;
        kindLabel: string;
        state: string;
        stateLabel: string;
        proof: string;
        objective: string;
        historical: boolean;
        currentVersion?: string;
        facts: { name: string; value: string }[];
        type: string;
        details: { title: string; value: unknown; id: string }[];
        artifacts: { kind: 'source' | 'check'; label: string; attributes: Record<string, string> }[];
        hasChecks: boolean;
      };
    };

export type TaskInspector = {
  update(props: string): void;
  set_observation(observation: string): void;
  select_task(
    id: string,
    version: string | undefined,
    localize: typeof localizeText,
    tokenText: (count: number) => string,
  ): void;
  free(): void;
};

export type TaskInspectorRuntime = {
  WorkbenchTaskInspector: new (root: HTMLElement, translate: typeof t) => TaskInspector;
};

let runtime: TaskInspectorRuntime;

export function setTaskInspectorRuntime(module: TaskInspectorRuntime) {
  runtime = module;
}

export function createTaskInspector(root: HTMLElement) {
  const inspector = new runtime.WorkbenchTaskInspector(root, t);
  let lastObservation: WebObservation | undefined;
  return {
    update: (props: TaskInspectorProps) => inspector.update(JSON.stringify(props)),
    observe(
      observation: WebObservation | undefined,
      id: string,
      version: string | undefined,
      tokenText: (count: number) => string,
    ) {
      if (observation !== lastObservation) {
        inspector.set_observation(
          observation
            ? JSON.stringify({
                tasks: observation.inspection.tasks,
                history: observation.history,
                blockers: observation.inspection.mathematics.snapshot.blockers,
                sources: observation.sources.map(({ source, dependencySources, ...identity }) => identity),
                checks: observation.checks.map(({ record, ...identity }) => identity),
              })
            : '{}',
        );
        lastObservation = observation;
      }
      inspector.select_task(id, version, localizeText, tokenText);
    },
    free: () => inspector.free(),
  };
}
