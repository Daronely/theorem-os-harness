import type { SolutionRoute } from '../../apps/web/solutionRoute';
import { pageRuntime } from './pageRuntime';
import type { Locale } from './site';
import type { ArchiveIndexSource, ArchiveProcess, ArchiveRecord } from './types';

type Run = ArchiveProcess['runs'][number];
type RouteRecord = Pick<ArchiveRecord, 'id' | 'title' | 'summary' | 'en' | 'status' | 'updatedAt' | 'campaign'> & {
  sources: ArchiveIndexSource[];
};

/** Every record has a source route; recorded runs and precise explanations add independent views. */
export function archiveSolutionRoutes(
  record: RouteRecord,
  process: ArchiveProcess,
  run: Run | undefined,
  locale: Locale,
): SolutionRoute[] {
  return JSON.parse(
    pageRuntime.build_archive_solution_routes(
      JSON.stringify(record),
      JSON.stringify(process),
      JSON.stringify(run ?? null),
      locale === 'en',
    ),
  );
}
