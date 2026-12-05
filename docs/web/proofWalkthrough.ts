import type { ArchiveIndexRecord, ArchiveProcess } from './types';
import type { ProofWalkthrough } from './proofWalkthroughTypes';

type Run = ArchiveProcess['runs'][number];

export function selectedProofWalkthrough(
  record: Pick<ArchiveIndexRecord, 'id' | 'campaign'>,
  process: ArchiveProcess,
  run: Run,
): ProofWalkthrough | undefined {
  const walkthrough = process.walkthrough;
  return walkthrough?.recordId === record.id &&
    walkthrough.runId === run.runId &&
    walkthrough.runId === record.campaign?.runId &&
    walkthrough.proofSha256 === record.campaign.proofSha256 &&
    process.sources?.[walkthrough.proofSha256]
    ? walkthrough
    : undefined;
}
