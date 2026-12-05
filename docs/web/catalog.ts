import fs from 'node:fs';
import path from 'node:path';
import crypto from 'node:crypto';
import { z } from 'zod';
import type { ArchiveCatalog, ArchiveIndex, ArchiveProcess, ArchiveRecord, ArchiveSource } from './types';
import { siteRepository } from './site';
import { campaignRecords } from './campaignCatalog';
import { withArchiveSourceRoute } from './archiveSourceRoute';
import { proofSolutionMode } from './proofSolution';
import publicArchiveDescriptions from './public-archive-descriptions.json';

const identifier = z.string().regex(/^[a-z0-9_]+$/);
const digest = z.string().regex(/^[a-f0-9]{64}$/);
const commit = z.string().regex(/^[a-f0-9]{40}$/);
const date = z.string().datetime({ offset: true });
const httpsUrl = z
  .string()
  .url()
  .refine(value => new URL(value).protocol === 'https:');
const acceptedEntrySchema = z.object({
  problem_id: identifier,
  directory: identifier,
  statement_revision: z.number().int().positive(),
  model: z.string().min(1),
  status: z.literal('official_accepted'),
  submission_url: httpsUrl,
  result_url: httpsUrl,
  result_reported_at: date,
  result_body: z.string(),
  original_source_url: httpsUrl,
  original_source_commit: commit,
  source_sha256: z.record(digest),
});
const acceptedSchema = z.array(acceptedEntrySchema);
const submittedSchema = z.array(
  acceptedEntrySchema
    .omit({
      status: true,
      result_url: true,
      result_reported_at: true,
      result_body: true,
    })
    .extend({ status: z.literal('local_verified_pending_official') }),
);
const submittedResultsSchema = z.object({
  schema: z.literal('theoremos.lean-eval-official-results.v1'),
  submission_manifest_sha256: digest,
  submission_url: httpsUrl,
  result_url: httpsUrl,
  result_reported_at: date,
  result_author: z.literal('github-actions[bot]'),
  result_body: z.string().min(1),
  problems: z.array(
    z.object({
      problem_id: identifier,
      statement_revision: z.number().int().positive(),
      status: z.literal('official_accepted'),
    }),
  ),
});
const snapshotSchema = z.object({
  schema: z.literal('lean-eval.in-progress-snapshot.v1'),
  status: z.literal('in_progress_not_officially_accepted'),
  captureFinishedAt: date,
  problems: z.array(
    z.object({
      problemId: identifier,
      directory: identifier,
      runId: z.string().uuid(),
      phase: z.string(),
      turns: z.number().int().nonnegative(),
      workers: z.number().int().positive(),
    }),
  ),
});
const manifestSchema = z.object({
  problemId: identifier,
  runId: z.string().uuid(),
  status: z.literal('in_progress_not_officially_accepted'),
  capturedAt: date,
  model: z.string().min(1),
  projectRelative: z.string().regex(/^generated\/[a-z0-9_]+$/),
  taskStatuses: z.record(z.number().int().nonnegative()),
  files: z.array(z.object({ file: z.string(), sha256: digest })),
});
const legacyLocalSchema = z.object({
  problem_id: identifier,
  source_proof_commit: commit.optional(),
  source_sha256: z.record(digest).default({}),
  local_evaluation: z.object({
    status: z.string(),
    kernel_verified: z.boolean(),
    official_comparator: z.string().optional(),
    kernel_receipt: z.string().optional(),
    axioms: z.array(z.string()).default([]),
  }),
  production: z
    .object({
      mode: z.string(),
      human_direction: z.string().optional(),
      fresh_from_zero: z.boolean().optional(),
    })
    .optional(),
});
const publishedFilesSchema = z.record(z.object({ sha256: digest, bytes: z.number().int().nonnegative() }));
const publishedEvidenceSchema = z
  .object({
    schema: z.literal('theorem-os.leaneval.submission-evidence.v1'),
    problem_id: identifier,
    candidate_commit: commit,
    files: publishedFilesSchema,
    kernel_acceptance: z.array(z.string()),
    local_official_comparator: z.object({ status: z.string(), exitCode: z.number().int() }),
  })
  .transform(evidence => ({
    problem_id: evidence.problem_id,
    source_proof_commit: evidence.candidate_commit,
    source_sha256: Object.fromEntries(Object.entries(evidence.files).map(([file, value]) => [file, value.sha256])),
    local_evaluation: {
      status: evidence.local_official_comparator.status,
      kernel_verified:
        evidence.local_official_comparator.status === 'official_verified' &&
        evidence.local_official_comparator.exitCode === 0 &&
        evidence.kernel_acceptance.includes('nanoda') &&
        evidence.kernel_acceptance.includes('Lean default kernel'),
      official_comparator: evidence.local_official_comparator.status,
      axioms: [],
    },
  }));
const submissionProvenanceSchema = z
  .object({
    schema: z.literal('theoremos.lean-eval-submission-provenance.v1'),
    problem: z
      .object({
        problemId: identifier,
        solverCommit: commit,
        files: publishedFilesSchema,
        localOfficialReceipt: z.object({
          problemId: identifier,
          proofHash: digest,
          receiptId: z.string().min(1),
          status: z.string(),
          verifier: z.string(),
          exitCode: z.number().int(),
          timedOut: z.boolean(),
        }),
      })
      .refine(
        problem =>
          problem.localOfficialReceipt.problemId === problem.problemId &&
          problem.localOfficialReceipt.proofHash === problem.files['Submission.lean']?.sha256,
        'Local receipt does not match the published problem and proof',
      ),
  })
  .transform(({ problem }) => ({
    problem_id: problem.problemId,
    source_proof_commit: problem.solverCommit,
    source_sha256: Object.fromEntries(Object.entries(problem.files).map(([file, value]) => [file, value.sha256])),
    local_evaluation: {
      status: problem.localOfficialReceipt.status,
      kernel_verified:
        problem.localOfficialReceipt.status === 'official_verified' &&
        problem.localOfficialReceipt.verifier === 'official-comparator' &&
        problem.localOfficialReceipt.exitCode === 0 &&
        !problem.localOfficialReceipt.timedOut,
      official_comparator: problem.localOfficialReceipt.status,
      kernel_receipt: problem.localOfficialReceipt.receiptId,
      axioms: [],
    },
  }));
// Normalize published evidence for display; retain every original evidence file unchanged.
const localSchema = z
  .union([legacyLocalSchema, publishedEvidenceSchema, submissionProvenanceSchema])
  .pipe(legacyLocalSchema);

const descriptions: Record<
  string,
  Pick<ArchiveRecord, 'title' | 'subtitle' | 'area' | 'summary' | 'declaration' | 'en'>
> = publicArchiveDescriptions;

function description(id: string) {
  return (
    descriptions[id] ?? {
      title: id.replaceAll('_', ' '),
      subtitle: id,
      area: '数学',
      summary: 'Lean-Eval 证明档案。',
      en: { subtitle: id, area: 'Mathematics', summary: 'A Lean-Eval proof archive.' },
    }
  );
}

function readJson(root: string, relative: string): unknown {
  return JSON.parse(fs.readFileSync(path.join(root, relative), 'utf8'));
}

function checkedFile(root: string, relative: string, expected: string): Buffer {
  const location = path.resolve(root, relative);
  if (!location.startsWith(path.resolve(root) + path.sep)) throw new Error(`Invalid archive path: ${relative}`);
  const bytes = fs.readFileSync(location);
  if (crypto.createHash('sha256').update(bytes).digest('hex') !== expected) {
    throw new Error(`Archive checksum mismatch: ${relative}`);
  }
  return bytes;
}

export function buildSiteCatalog(root: string, archiveRevision: string): ArchiveCatalog {
  commit.parse(archiveRevision);
  // Sources link to the public repository, preserving each proof package's original directory.
  const repository = siteRepository;
  const sourceUrl = (relative: string) => `${repository}/blob/main/${relative}`;
  const source = (relative: string, name: string, expected: string): ArchiveSource => {
    const code = checkedFile(root, relative, expected).toString('utf8');
    return {
      name,
      path: relative,
      url: sourceUrl(relative),
      sha256: expected,
      lines: code.split('\n').length - Number(code.endsWith('\n')),
      code,
    };
  };
  const accepted = acceptedSchema
    .parse(readJson(root, 'accepted/accepted.json'))
    .map(entry => ({ entry, base: `accepted/${entry.directory}` }));
  const submittedResults = 'submitted/official-results.json';
  if (fs.existsSync(path.join(root, submittedResults))) {
    const result = submittedResultsSchema.parse(readJson(root, submittedResults));
    const submitted = submittedSchema.parse(
      JSON.parse(checkedFile(root, 'submitted/submitted.json', result.submission_manifest_sha256).toString('utf8')),
    );
    for (const problem of result.problems) {
      const entry = submitted.find(entry => entry.problem_id === problem.problem_id);
      if (
        !entry ||
        entry.statement_revision !== problem.statement_revision ||
        entry.submission_url !== result.submission_url
      ) {
        throw new Error(`Official result identity mismatch: ${problem.problem_id}`);
      }
      accepted.push({
        entry: acceptedEntrySchema.parse({
          ...entry,
          ...problem,
          result_url: result.result_url,
          result_reported_at: result.result_reported_at,
          result_body: result.result_body,
        }),
        base: `submitted/${entry.directory}`,
      });
    }
  }
  const snapshot = snapshotSchema.parse(readJson(root, 'in-progress/snapshot.json'));
  const records: ArchiveRecord[] = accepted.map(({ entry, base }) => {
    if (entry.directory !== entry.problem_id) throw new Error(`Archive identity mismatch: ${entry.problem_id}`);
    for (const [file, expected] of Object.entries(entry.source_sha256)) checkedFile(root, `${base}/${file}`, expected);
    const sources = Object.entries(entry.source_sha256)
      .filter(([file]) => file.endsWith('.lean'))
      .map(([file, expected]) => source(`${base}/${file}`, file, expected));
    if (!sources.some(file => file.name === 'Submission.lean'))
      throw new Error(`Missing proof source: ${entry.problem_id}`);
    const record: ArchiveRecord = {
      id: entry.problem_id,
      ...description(entry.problem_id),
      status: entry.status,
      model: entry.model,
      updatedAt: entry.result_reported_at,
      archiveUrl: `${repository}/tree/main/${base}`,
      sources,
      official: {
        statementRevision: entry.statement_revision,
        submissionUrl: entry.submission_url,
        resultUrl: entry.result_url,
        resultBody: entry.result_body,
        sourceUrl: entry.original_source_url,
        sourceCommit: entry.original_source_commit,
        checksums: entry.source_sha256,
      },
    };
    if (entry.source_sha256['verification.json']) {
      const local = localSchema.parse(readJson(root, `${base}/verification.json`));
      if (local.problem_id !== entry.problem_id) throw new Error(`Evaluation identity mismatch: ${entry.problem_id}`);
      record.local = {
        status: local.local_evaluation.status,
        kernelVerified: local.local_evaluation.kernel_verified,
        comparator: local.local_evaluation.official_comparator,
        receipt: local.local_evaluation.kernel_receipt,
        sourceProofCommit: local.source_proof_commit,
        sourceBinding: !Object.keys(local.source_sha256).length
          ? 'unrecorded'
          : Object.entries(local.source_sha256).every(([file, hash]) => entry.source_sha256[file] === hash)
            ? 'matches'
            : 'differs',
        axioms: local.local_evaluation.axioms,
        url: sourceUrl(`${base}/verification.json`),
        production: local.production
          ? {
              mode: local.production.mode,
              humanDirection: local.production.human_direction,
              freshFromZero: local.production.fresh_from_zero,
            }
          : undefined,
      };
    }
    return record;
  });
  const acceptedIds = new Set(accepted.map(({ entry }) => entry.problem_id));
  for (const entry of snapshot.problems) {
    // Historical snapshots remain intact after their final proofs receive acceptance.
    if (acceptedIds.has(entry.problemId)) continue;
    const base = `in-progress/${entry.directory}`;
    const manifest = manifestSchema.parse(readJson(root, `${base}/manifest.json`));
    if (
      entry.problemId !== entry.directory ||
      manifest.problemId !== entry.problemId ||
      manifest.runId !== entry.runId
    ) {
      throw new Error(`Snapshot identity mismatch: ${entry.problemId}`);
    }
    const project = `workers/solver/${manifest.projectRelative}`;
    const selected = ['Submission.lean', 'Challenge.lean', 'Submission/Helpers.lean'];
    const sources = selected.flatMap(name => {
      const file = manifest.files.find(item => item.file === `${project}/${name}`);
      return file ? [source(`${base}/${file.file}`, name, file.sha256)] : [];
    });
    if (!sources.length) throw new Error(`Missing snapshot source: ${entry.problemId}`);
    records.push({
      id: entry.problemId,
      ...description(entry.problemId),
      status: snapshot.status,
      model: manifest.model,
      updatedAt: manifest.capturedAt,
      archiveUrl: `${repository}/tree/main/${base}`,
      sources,
      snapshot: {
        runId: entry.runId,
        phase: entry.phase,
        turns: entry.turns,
        workers: entry.workers,
        taskStatuses: manifest.taskStatuses,
      },
    });
  }
  const campaign = campaignRecords(root);
  records.push(...campaign.records);
  if (new Set(records.map(record => record.id)).size !== records.length) throw new Error('Duplicate archive problem');
  return {
    schema: 'theoremos.public-archive.v1',
    repository,
    archiveRevision,
    snapshotAt: [snapshot.captureFinishedAt, campaign.capturedAt ?? ''].sort().at(-1)!,
    records: records
      .map(record => (record.process?.sourceRoute ? record : withArchiveSourceRoute(record)))
      .sort((a, b) => b.updatedAt.localeCompare(a.updatedAt)),
  };
}

/** Drop the Lean source text from the bundled index and keep a short statement excerpt for the overview. */
export function archiveIndex(catalog: ArchiveCatalog): ArchiveIndex {
  return {
    ...catalog,
    records: catalog.records.map(record => {
      const main =
        record.sources.find(
          file =>
            file.name ===
            (record.status === 'in_progress_not_officially_accepted' ? 'Challenge.lean' : 'Submission.lean'),
        ) ?? record.sources[0];
      const lines = main.code.split('\n');
      const start = Math.max(
        0,
        lines.findIndex(line => record.declaration && line.startsWith(record.declaration)),
      );
      const { process: _process, ...summary } = record;
      const reading = record.process ? archiveReadingScript(record) : undefined;
      return {
        ...summary,
        ...(record.campaign && record.process ? { readingMode: proofSolutionMode(record, record.process) } : {}),
        ...(record.process && record.processSummary
          ? {
              processSummary: {
                ...record.processSummary,
                version: crypto.createHash('sha256').update(archiveProcessScript(record)).digest('hex').slice(0, 16),
                ...(reading
                  ? { readingVersion: crypto.createHash('sha256').update(reading).digest('hex').slice(0, 16) }
                  : {}),
              },
            }
          : {}),
        excerpt: lines.slice(start, start + 7).join('\n'),
        sources: record.sources.map(({ code: _code, ...source }) => source),
      };
    }),
  };
}
/** One script per record, so the archive also loads sources from file:// previews where fetch is unavailable. */
export function archiveSourceScript(record: ArchiveRecord): string {
  return `(window.theoremosSources??={})[${JSON.stringify(record.id)}]=${JSON.stringify(Object.fromEntries(record.sources.map(source => [source.name, source.code])))};\n`;
}

export function archiveProcessScript(record: ArchiveRecord): string {
  return `(window.theoremosProcesses??={})[${JSON.stringify(record.id)}]=${JSON.stringify(record.process)};\n`;
}

/**
 * Reading needs one accepted run, the accepted proof's bytes and that file's declaration positions; route maps, every
 * historical source and every declaration's proof text belong to the process tab. Projecting those out keeps the
 * read-proof view on a few dozen kilobytes instead of several megabytes.
 */
export type ArchiveReadingProcess = Pick<
  ArchiveProcess,
  'walkthrough' | 'explanations' | 'sources' | 'runs' | 'sourceRoute'
>;

export function readingProcess(record: ArchiveRecord): ArchiveReadingProcess | undefined {
  const process = record.process,
    campaign = record.campaign;
  if (!process || !campaign) return undefined;
  const run = process.runs.find(
    candidate => candidate.runId === campaign.runId && candidate.resultStatus === 'evaluated_passed',
  );
  const source = process.sources?.[campaign.proofSha256];
  if (!run || !source) return undefined;
  const walkthrough =
    process.walkthrough?.recordId === record.id &&
    process.walkthrough.runId === campaign.runId &&
    process.walkthrough.proofSha256 === campaign.proofSha256
      ? process.walkthrough
      : undefined;
  const file = process.sourceRoute?.files.find(item => item.sha256 === campaign.proofSha256);
  // Reading anchors cite declaration ranges only; the proof blocks keep their places with no source text.
  const marked = file && {
    ...file,
    code: '',
    declarations: file.declarations.map(declaration => ({
      ...declaration,
      steps: declaration.steps.map(step => ({ ...step, code: '' })),
    })),
  };
  return {
    ...(walkthrough ? { walkthrough } : {}),
    ...(process.explanations?.length ? { explanations: process.explanations } : {}),
    sources: {
      [campaign.proofSha256]: source,
      ...Object.fromEntries(
        (process.explanations ?? [])
          .flatMap(item => item.sources)
          .flatMap(item => (process.sources?.[item.sha256] ? [[item.sha256, process.sources[item.sha256]]] : [])),
      ),
    },
    runs: [run],
    ...(marked ? { sourceRoute: { files: [marked] } } : {}),
  };
}

export function archiveReadingScript(record: ArchiveRecord): string | undefined {
  const reading = readingProcess(record);
  return reading
    ? `(window.theoremosReadingProcesses??={})[${JSON.stringify(record.id)}]=${JSON.stringify(reading)};\n`
    : undefined;
}
