import type { SourceContext, SourceLocation } from './sourceLocation';

// The asset builder embeds the Rust module in a classic script for file:// previews.
type PageRuntime = {
  verify_source_location(location: SourceLocation | undefined, context: SourceContext): boolean;
  render_global_trajectory(
    record: string,
    process: string,
    english: boolean,
    run: string | undefined,
    acceptance: string | undefined,
    evidence: string | undefined,
    statusLabel?: (value: string) => string,
  ): string;
  retained_task_sources(before: string, after: string): number;
  source_mathematics(record: string, process: string): string | undefined;
  render_proof_solution(record: string, process: string, english: boolean, workbenchHref: string): string;
  render_proof_route(walkthrough: string, english: boolean, expanded: boolean): string;
  build_archive_solution_routes(record: string, process: string, run: string, english: boolean): string;
  build_solution_route(input: string): string;
  SolutionRouteView: new (
    root: HTMLElement,
    model: string,
    compact: boolean,
    onSelect?: (id: string) => void,
    onOpen?: (target: string) => void,
    renderRich?: (root: HTMLElement, text: string, prose: boolean) => void,
  ) => {
    update(model: string): void;
    select(id: string): void;
    destroy(): void;
    free(): void;
  };
  solution_route_layout(model: string, visibleIds: string): string;
  solution_route_visible_selection(model: string, visibleIds: string, selected: string): string;
  archive_roadmap_mode(): string;
  layout_task_graph(ids: string, edges: string, metrics: string): string;
  build_archive_roadmap(run: string, acceptedRun: string | undefined, english: boolean): string;
  render_archive_roadmap(
    model: string,
    run: string,
    selected: string,
    english: boolean,
    inspectorId: string | undefined,
    mode: string,
  ): string;
  render_archive_process(record: string, process: string, selection: string, english: boolean): string;
};

export const pageRuntime = (globalThis as typeof globalThis & { theoremosPage: PageRuntime }).theoremosPage;
