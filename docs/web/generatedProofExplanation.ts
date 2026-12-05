import type { ArchiveIndexRecord, ArchiveProcess, ArchiveProofExplanation } from './types';
import type { Locale } from './site';

type ProofRecord = Pick<ArchiveIndexRecord, 'campaign' | 'sources'>;
/** Generated CLI content is bound to the accepted run and each actual source file, including local imports. */
export function selectedGeneratedExplanations(
  record: ProofRecord,
  process: ArchiveProcess,
  locale: Locale,
): ArchiveProofExplanation[] {
  const campaign = record.campaign;
  if (!campaign) return [];
  const valid = (process.explanations ?? []).filter(
    item =>
      item.runId === campaign.runId &&
      item.proofCommit === campaign.proofCommit &&
      item.proofSha256 === campaign.proofSha256 &&
      campaign.targets.includes(item.target) &&
      item.sources.every(
        source =>
          record.sources.some(file => file.name === source.name && file.sha256 === source.sha256) &&
          process.sources?.[source.sha256]?.sha256 === source.sha256,
      ) &&
      item.sections.every(section =>
        item.sources.some(source => source.name === section.file && source.sha256 === section.sha256),
      ),
  );
  return campaign.targets.flatMap(
    target =>
      valid.find(item => item.target === target && item.language === locale) ??
      valid.find(item => item.target === target) ??
      [],
  );
}
