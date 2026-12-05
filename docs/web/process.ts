import { pageRuntime } from './pageRuntime';
import type { ArchiveIndexRecord, ArchiveProcess } from './types';
import type { Locale } from './site';

export interface ProcessSelection {
  run: string;
  task: string;
  step: string;
  filter: 'all' | 'checks' | 'decisions';
  code: 'closed' | 'source' | 'diff';
  view: 'global' | 'roadmap' | 'steps';
  node: string;
}
export const emptyProcessSelection = (): ProcessSelection => ({
  run: '',
  task: '',
  step: '',
  filter: 'all',
  code: 'closed',
  view: 'global',
  node: '',
});
export function renderArchiveProcess(
  record: ArchiveIndexRecord,
  process: ArchiveProcess,
  selection: ProcessSelection,
  locale: Locale,
): string {
  const pane = JSON.parse(
    pageRuntime.render_archive_process(
      JSON.stringify(record),
      JSON.stringify(process),
      JSON.stringify(selection),
      locale === 'en',
    ),
  ) as { html: string; node: string };
  selection.node = pane.node;
  return pane.html;
}
