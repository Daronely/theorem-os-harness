import type { WebObservation } from '../collaboration';
import { t } from '../i18n';

type TaskBrowser = {
  set_observation(json: string): void;
  visible_tasks(route: string, state: string, query: string): Uint32Array;
  render_controls(
    root: HTMLElement,
    route: string,
    state: string,
    query: string,
    count: number,
    translate: typeof t,
  ): void;
  free(): void;
};

export type TaskBrowserRuntime = { WorkbenchTaskBrowser: new () => TaskBrowser };
let runtime: TaskBrowserRuntime;

export function setTaskBrowserRuntime(module: TaskBrowserRuntime) {
  runtime = module;
}

export function createTaskBrowser(root: HTMLElement) {
  const native = new runtime.WorkbenchTaskBrowser();
  const state = root.querySelector<HTMLSelectElement>('[data-collab-task-state]')!;
  const search = root.querySelector<HTMLInputElement>('[data-collab-task-search]')!;
  let lastObservation: WebObservation | undefined;
  return {
    visible(observation: WebObservation, route: string, renderControls = false) {
      const tasks = observation.inspection.tasks;
      if (lastObservation !== observation) {
        native.set_observation(
          JSON.stringify({
            tasks: tasks.map(
              ({ id, theorem, objective, type, owner, group, status, control, plannedDependencies }) => ({
                id,
                theorem,
                objective,
                type,
                owner,
                group,
                status,
                control,
                plannedDependencies,
              }),
            ),
            routes: observation.plan?.proofRoutes ?? [],
            progress: observation.inspection.mathematics.snapshot.routes,
          }),
        );
        lastObservation = observation;
      }
      const visible = native.visible_tasks(route, state.value, search.value);
      if (renderControls) native.render_controls(root, route, state.value, search.value, visible.length, t);
      return Array.from(visible, index => tasks[index]!);
    },
    free: () => native.free(),
  };
}
