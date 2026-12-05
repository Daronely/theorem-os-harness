import type { WebObservation } from '../collaboration';
import { locale, localizeText, t } from '../i18n';
import type { TaskCard } from './ui/TaskBoard';

export type TaskFeedback = { taskId: string; taskVersion: string; total: number; attention: number };
type CardProjection = {
  cards: (TaskCard & { dependencies: string })[];
  legend: [string, string] | null;
};

type TaskBrowser = {
  set_observation(json: string): void;
  visible_tasks(route: string, state: string, query: string): Uint32Array;
  set_feedback(json: string): void;
  project_cards(
    visible: string,
    selected: string,
    version: string | undefined,
    translate: typeof t,
    localize: typeof localizeText,
    english: boolean,
  ): string;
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
  let lastFeedback: ReadonlyMap<string, TaskFeedback> | undefined;
  return {
    visible(observation: WebObservation, route: string, renderControls = false) {
      const tasks = observation.inspection.tasks;
      if (lastObservation !== observation) {
        native.set_observation(
          JSON.stringify({
            tasks: tasks.map(
              ({
                id,
                version,
                kind,
                theorem,
                objective,
                type,
                owner,
                group,
                status,
                control,
                plannedDependencies,
                proof,
                usage,
              }) => ({
                id,
                version,
                kind,
                theorem,
                objective,
                type,
                owner,
                group,
                status,
                control,
                plannedDependencies,
                proof: { status: proof.status },
                usage,
              }),
            ),
            routes: observation.plan?.proofRoutes ?? [],
            progress: observation.inspection.mathematics.snapshot.routes,
            workers: observation.inspection.workers.map(({ id, role }) => ({ id, role })),
            usage: observation.inspection.usage,
          }),
        );
        lastObservation = observation;
      }
      const visible = native.visible_tasks(route, state.value, search.value);
      if (renderControls) native.render_controls(root, route, state.value, search.value, visible.length, t);
      return Array.from(visible, index => tasks[index]!);
    },
    cards(
      visible: readonly { id: string }[],
      selected: string,
      version: string | undefined,
      feedback: ReadonlyMap<string, TaskFeedback> | undefined,
    ): CardProjection {
      if (lastFeedback !== feedback) {
        native.set_feedback(JSON.stringify(feedback ? [...feedback.values()] : []));
        lastFeedback = feedback;
      }
      return JSON.parse(
        native.project_cards(
          JSON.stringify(visible.map(task => task.id)),
          selected,
          version,
          t,
          localizeText,
          locale === 'en',
        ),
      );
    },
    free: () => native.free(),
  };
}
