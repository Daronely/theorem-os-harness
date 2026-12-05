export type GraphEdge = { from: string; to: string; kind: 'and' | 'or' };
export type GraphLayout = {
  positions: Map<string, { x: number; y: number }>;
  paths: { edge: GraphEdge; d: string }[];
  width: number;
  height: number;
  /** Top of the grid of unconnected tasks, when the graph has both connected and unconnected tasks. */
  independentTop?: number;
};
export type GraphMetrics = {
  width: number;
  cardHeight: number;
  columnGap: number;
  rowGap: number;
  lane: number;
  margin: number;
};

export const graphMetrics: GraphMetrics = {
  width: 218,
  cardHeight: 104,
  columnGap: 84,
  rowGap: 22,
  lane: 14,
  margin: 20,
};
/** Large plans drop the objective and owner lines from graph cards; the inspector and list keep them. */
export const compactGraphMetrics: GraphMetrics = {
  width: 184,
  cardHeight: 54,
  columnGap: 64,
  rowGap: 12,
  lane: 10,
  margin: 16,
};
export const compactGraphTasks = 30;
/** Height reserved above the grid of unconnected tasks for its caption. */
export const independentCaption = 28;

type RawLayout = Omit<GraphLayout, 'positions'> & {
  positions: [string, { x: number; y: number }][];
};
type LayoutTaskGraph = (ids: string, edges: string, metrics: string) => string;
type TaskGraphRuntime = { layout_task_graph: LayoutTaskGraph };
let workbenchLayout: LayoutTaskGraph | undefined;

/** The workbench initializes its browser runtime before opening its run views. */
export async function loadTaskGraphLayout(): Promise<void> {
  if (workbenchLayout) return;
  const path = '/browser/workbench.js';
  const module: TaskGraphRuntime & { default(): Promise<unknown> } = await import(path);
  await module.default();
  workbenchLayout = module.layout_task_graph;
}

export function layoutTaskGraph(
  ids: readonly string[],
  edges: readonly GraphEdge[],
  metrics: GraphMetrics = graphMetrics,
): GraphLayout {
  const classic = (globalThis as typeof globalThis & { theoremosPage?: TaskGraphRuntime }).theoremosPage;
  const layout = workbenchLayout ?? classic?.layout_task_graph;
  if (!layout) throw new Error('The task graph runtime is unavailable');
  const graph: RawLayout = JSON.parse(layout(JSON.stringify(ids), JSON.stringify(edges), JSON.stringify(metrics)));
  return { ...graph, positions: new Map(graph.positions) };
}
