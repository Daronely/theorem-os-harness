import type { ArchiveIndexRecord, ArchiveProcess } from './types';
import type { Localized } from './proofWalkthroughTypes';
import { pageRuntime } from './pageRuntime';

type Overview = {
  recordId: string;
  runId: string;
  challengeSha: string;
  proofSha: string;
  title: Localized;
  setup: Localized;
  assumptions: Localized[];
  notation: Localized[];
  targets: { name: string; meaning: Localized }[];
  relationship: Localized;
  outline: { text: Localized; declarations: string[] }[];
};
type ProofRecord = Pick<ArchiveIndexRecord, 'id' | 'campaign' | 'sources'>;

export function sourceMathematics(record: ProofRecord, process: ArchiveProcess): Overview | undefined {
  const json = pageRuntime.source_mathematics(JSON.stringify(record), JSON.stringify(process));
  return json ? (JSON.parse(json) as Overview) : undefined;
}
