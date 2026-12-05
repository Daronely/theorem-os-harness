import type { ArchiveIndexRecord, ArchiveProcess } from './types';
import type { Locale } from './site';
import { pageRuntime } from './pageRuntime';

type Run = ArchiveProcess['runs'][number];
export interface ArchiveRoadmapNode {
  id: string;
  kind: 'problem' | 'plan' | 'task' | 'check' | 'review' | 'acceptance' | 'end';
  title: string;
  status: string;
  taskId?: string;
  stepId?: string;
  checkIds: string[];
  deliveryIds: string[];
}
export interface ArchiveRoadmap {
  nodes: ArchiveRoadmapNode[];
  edges: { from: string; to: string; kind: 'dependency' | 'flow' }[];
}
/** Solid arrows are recorded dependencies. Dotted arrows describe research stages. */
export function buildArchiveRoadmap(record: ArchiveIndexRecord, run: Run, locale: Locale): ArchiveRoadmap {
  return JSON.parse(pageRuntime.build_archive_roadmap(JSON.stringify(run), record.campaign?.runId, locale === 'en'));
}

export function renderArchiveRoadmap(
  model: ArchiveRoadmap,
  run: Run,
  selected: string,
  locale: Locale,
  inspectorId: string | null = 'process-map-inspector',
): string {
  return pageRuntime.render_archive_roadmap(
    JSON.stringify(model),
    JSON.stringify(run),
    selected,
    locale === 'en',
    inspectorId ?? undefined,
    pageRuntime.archive_roadmap_mode(),
  );
}
