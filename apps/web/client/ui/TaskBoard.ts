import { compactGraphMetrics, graphMetrics } from '../taskGraphLayout';
import { t } from '../../i18n';

export type TaskCard = {
  id: string;
  version: string;
  kind: string;
  kindLabel: string;
  state: string;
  stateLabel: string;
  /** The task's theorem as a reader knows it, or its id; `owner` is the Agent's name. */ name: string;
  objective: string;
  owner: string;
  proof: string;
  proofLabel: string;
  selected: boolean;
  feedback?: { total: number; attention: number };
  /** Provider-reported tokens of this task's turns; share is relative to the task with the most. */
  tokens?: { label: string; share: number; detail: string };
};
export type TaskEdgePath = { from: string; to: string; kind: 'and' | 'or'; d: string };

type Graph = {
  cards: readonly TaskCard[];
  edges: readonly TaskEdgePath[];
  positions: ReadonlyMap<string, { x: number; y: number }>;
  width: number;
  height: number;
  selected: string;
  compact?: boolean;
  independentTop?: number;
};

type TaskBoard = {
  update_graph(props: string): void;
  update_list(cards: string): void;
  free(): void;
};

export type TaskBoardRuntime = {
  WorkbenchTaskBoard: new (root: HTMLElement, graph: boolean, translate: typeof t) => TaskBoard;
  WorkbenchGraphViewport: new (
    root: HTMLElement,
    translate: typeof t,
  ) => {
    set_layout(width: number, height: number): void;
    free(): void;
  };
};

let runtime: TaskBoardRuntime;

export function setTaskBoardRuntime(module: TaskBoardRuntime) {
  runtime = module;
}

export function createTaskGraphViewport(root: HTMLElement) {
  return new runtime.WorkbenchGraphViewport(root, t);
}

export function createTaskBoard(root: HTMLElement, graph: boolean) {
  const board = new runtime.WorkbenchTaskBoard(root, graph, t);
  return {
    updateGraph({ positions, ...props }: Graph) {
      board.update_graph(
        JSON.stringify({
          ...props,
          positions: Object.fromEntries(positions),
          captionMargin: (props.compact ? compactGraphMetrics : graphMetrics).margin,
        }),
      );
    },
    updateList(cards: readonly (TaskCard & { dependencies: string })[]) {
      board.update_list(JSON.stringify(cards));
    },
    free: () => board.free(),
  };
}
