import type { ArchiveIndexRecord, ArchiveProcess } from './types';
import type { Locale } from './site';
import type { pageRuntime } from './pageRuntime';
import { selectedProofWalkthrough } from './proofWalkthrough';
import { acceptedReadingProof } from './proofReadingContext';
import { selectedGeneratedExplanations } from './generatedProofExplanation';
export { theoremDirectoryReturn } from './proofReadingLocation';

type ProofRecord = Pick<ArchiveIndexRecord, 'id' | 'campaign' | 'sources'>;

/** A small directory label, derived from the same accepted identity as the full reader. */
export function proofSolutionMode(record: ProofRecord, process: ArchiveProcess): ArchiveIndexRecord['readingMode'] {
  const proof = acceptedReadingProof(record, process);
  return proof
    ? selectedGeneratedExplanations(record, process, 'zh').length ||
      selectedProofWalkthrough(record, process, proof.run)
      ? 'derivation'
      : 'source'
    : undefined;
}

export function proofSolutionTitle(record: ArchiveIndexRecord, locale: Locale): string {
  return record.campaign ? (locale === 'en' ? record.en?.subtitle : record.subtitle) || record.title : record.title;
}

type SolutionRecord = ProofRecord & Pick<ArchiveIndexRecord, 'summary' | 'en'>;

/** Read only the campaign's accepted proof. */
export function renderProofSolution(
  record: SolutionRecord,
  process: ArchiveProcess,
  locale: Locale,
  options: { workbenchHref?: string } = {},
): string {
  const runtime = (globalThis as typeof globalThis & { theoremosPage: typeof pageRuntime }).theoremosPage;
  return runtime.render_proof_solution(
    JSON.stringify(record),
    JSON.stringify(process),
    locale === 'en',
    options.workbenchHref ?? '',
  );
}
