import { h, render } from 'preact';
import { Rich, RichProse } from './client/richText';
import type { SolutionRoute, SolutionRouteNode } from './solutionRoute';

type Options = {
  onSelect?: (id: string) => void;
  onOpen?: (target: string) => void;
  compact?: boolean;
};

type Controller = {
  update(model: string): void;
  select(id: string): void;
  destroy(): void;
  free(): void;
};

type Box = { x: number; y: number; width: number; height: number };

type Runtime = {
  SolutionRouteView: new (
    root: HTMLElement,
    model: string,
    compact: boolean,
    onSelect?: (id: string) => void,
    onOpen?: (target: string) => void,
    renderRich?: (root: HTMLElement, text: string, prose: boolean) => void,
  ) => Controller;
  solution_route_layout(model: string, visibleIds: string): string;
  solution_route_visible_selection(model: string, visibleIds: string, selected: string): string;
};

let workbench: Runtime | undefined;
let loading: Promise<void> | undefined;

function runtime() {
  return workbench ?? (globalThis as typeof globalThis & { theoremosPage?: Runtime }).theoremosPage;
}

export function loadSolutionRouteView(): Promise<void> {
  if (runtime()) return Promise.resolve();
  const path = '/browser/workbench.js';
  return (loading ??= import(path)
    .then(async (module: Runtime & { default(): Promise<unknown> }) => {
      await module.default();
      workbench = module;
    })
    .catch(error => {
      loading = undefined;
      throw error;
    }));
}

function requireRuntime(): Runtime {
  const value = runtime();
  if (!value) throw new Error('The solution route runtime is unavailable');
  return value;
}

export function visibleSolutionRouteSelection(
  model: SolutionRoute,
  nodes: readonly SolutionRouteNode[],
  selected: string,
): string {
  return requireRuntime().solution_route_visible_selection(
    JSON.stringify(model),
    JSON.stringify(nodes.map(node => node.id)),
    selected,
  );
}

export function solutionRouteLayout(model: SolutionRoute, nodes: readonly SolutionRouteNode[]) {
  const [positions, width, height]: [[string, Box][], number, number] = JSON.parse(
    requireRuntime().solution_route_layout(JSON.stringify(model), JSON.stringify(nodes.map(node => node.id))),
  );
  return { boxes: new Map(positions), width, height };
}

export function mountSolutionRoute(root: HTMLElement, initial: SolutionRoute, options: Options = {}) {
  const view = new (requireRuntime().SolutionRouteView)(
    root,
    JSON.stringify(initial),
    Boolean(options.compact),
    options.onSelect,
    options.onOpen,
    (element, text, prose) => {
      element.replaceChildren();
      render(h(prose ? RichProse : Rich, { text }), element);
    },
  );
  let mounted = true;
  return {
    select(id: string) {
      if (mounted) view.select(id);
    },
    update(model: SolutionRoute) {
      if (mounted) view.update(JSON.stringify(model));
    },
    destroy() {
      if (!mounted) return;
      mounted = false;
      view.destroy();
      view.free();
    },
  };
}
