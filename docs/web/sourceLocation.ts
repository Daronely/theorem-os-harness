import { pageRuntime } from './pageRuntime';
import type { ArchiveIndexRecord, ArchiveProcess } from './types';

export interface SourceLocation {
  recordId: string;
  tab: 'source' | 'process';
  name: string;
  sha256: string;
  line: number;
  endLine: number;
  run?: string;
  step?: string;
}
export interface SourceContext {
  record: Pick<ArchiveIndexRecord, 'id' | 'sources'>;
  tab: string;
  run: string;
  step: string;
  code: string;
  process?: ArchiveProcess;
}

export function verifiedSourceLocation(
  location: SourceLocation | undefined,
  context: SourceContext,
): SourceLocation | undefined {
  return pageRuntime.verify_source_location(location, context) ? location : undefined;
}
