import { pageRuntime } from './pageRuntime';
import type { Locale } from './site';
import type { ArchiveIndexRecord, ArchiveProcess } from './types';

type Run = ArchiveProcess['runs'][number];

/** Shared checked bytes and task identity establish retained evidence, without inferring a parent run. */
export function retainedTaskSources(before: Run, after: Run): number {
  return pageRuntime.retained_task_sources(
    JSON.stringify({ checks: before.checks }),
    JSON.stringify({ checks: after.checks }),
  );
}

export function renderGlobalTrajectory(
  record: ArchiveIndexRecord,
  process: ArchiveProcess,
  locale: Locale,
  statusLabel: (value: string | undefined) => string,
  options: { run?: string; acceptance?: string; evidence?: string } = {},
): string {
  return pageRuntime.render_global_trajectory(
    JSON.stringify(record),
    JSON.stringify(process),
    locale === 'en',
    options.run,
    options.acceptance,
    options.evidence,
    statusLabel,
  );
}
