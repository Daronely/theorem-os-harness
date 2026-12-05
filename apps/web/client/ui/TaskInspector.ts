import { t } from '../../i18n';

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
  return {
    update: (props: TaskInspectorProps) => inspector.update(JSON.stringify(props)),
    free: () => inspector.free(),
  };
}
