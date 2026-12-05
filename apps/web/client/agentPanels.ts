import type { WebInspectedTask, WebInspectedWorker, WebObservation } from '../collaboration';
import { locale, t } from '../i18n';

type AgentPanels = {
  update(observation: string, ended: boolean): void;
  free(): void;
};

export type AgentPanelsRuntime = {
  WorkbenchAgentPanels: new (element: HTMLElement, translate: typeof t, english: boolean) => AgentPanels;
};

let runtime: AgentPanelsRuntime;
export function setAgentPanelsRuntime(module: AgentPanelsRuntime) {
  runtime = module;
}

type AgentObservation = {
  workers: readonly Pick<
    WebInspectedWorker,
    | 'id'
    | 'role'
    | 'sessionRole'
    | 'scheduling'
    | 'phase'
    | 'turns'
    | 'task'
    | 'dispatchWait'
    | 'lastFailure'
    | 'recovery'
  >[];
  tasks: readonly Pick<WebInspectedTask, 'id' | 'theorem' | 'objective'>[];
  waiting?: WebObservation['inspection']['waiting'];
};

export function createAgentPanels(element: HTMLElement) {
  const native = new runtime.WorkbenchAgentPanels(element, t, locale === 'en');
  let last: AgentObservation | undefined;
  let lastEnded = false;
  return {
    update(observation: AgentObservation, ended: boolean) {
      if (last === observation && lastEnded === ended) return;
      const { workers, tasks, waiting } = observation;
      native.update(
        JSON.stringify({
          workers,
          tasks: tasks.map(({ id, theorem, objective }) => ({ id, theorem, objective })),
          waiting,
        }),
        ended,
      );
      last = observation;
      lastEnded = ended;
    },
    free: () => native.free(),
  };
}
