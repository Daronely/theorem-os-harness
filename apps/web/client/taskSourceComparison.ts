import type { WebTaskSource } from '../collaboration';

export type TaskSourceComparison = {
  readonly element: HTMLElement;
  update(sources: string, currentVersion: string): void;
  free(): void;
};

export type TaskSourceRuntime = {
  WorkbenchTaskSource: new (
    initial: string,
    sources: string,
    currentVersion: string,
    translate: typeof import('../i18n').t,
  ) => TaskSourceComparison;
  workbench_task_source_key(
    taskId: string,
    taskVersion: string,
    commit: string,
    sourceDigest: string,
    environmentDigest: string,
    file: string,
  ): string;
};

let runtime: TaskSourceRuntime;

export function setTaskSourceRuntime(module: TaskSourceRuntime) {
  runtime = module;
}

export function taskSourceKey(source: WebTaskSource) {
  return runtime.workbench_task_source_key(
    source.taskId,
    source.taskVersion,
    source.commit,
    source.sourceDigest,
    source.environmentDigest,
    source.file,
  );
}

export function createTaskSourceComparison(
  initial: WebTaskSource,
  sources: readonly WebTaskSource[],
  currentVersion: string,
  translate: typeof import('../i18n').t,
) {
  return new runtime.WorkbenchTaskSource(JSON.stringify(initial), JSON.stringify(sources), currentVersion, translate);
}
