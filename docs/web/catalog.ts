import fs from 'node:fs';
import path from 'node:path';
import crypto from 'node:crypto';
import { z } from 'zod';
import type { ArchiveCatalog, ArchiveIndex, ArchiveProcess, ArchiveRecord, ArchiveSource } from './types';
import { siteRepository } from './site';
import { campaignRecords } from './campaignCatalog';
import { withArchiveSourceRoute } from './archiveSourceRoute';
import { proofSolutionMode } from './proofSolution';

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
> = {
  annals_equiangular_lines_fixed_angle: {
    title: 'Equiangular lines',
    subtitle: '固定夹角等角线',
    area: '离散几何',
    summary: '关于固定夹角下等角线数量与谱半径阶的渐近关系。档案保留原始提交包及其官方验收结果。',
    declaration: 'theorem theorem_1_2',
    en: {
      subtitle: 'Equiangular lines with a fixed angle',
      area: 'Discrete geometry',
      summary:
        'The asymptotic relation between the number of equiangular lines with a fixed angle and the order of the spectral radius. The archive keeps the original submission package and its official result.',
    },
  },
  annals_rademacher_enflo_type: {
    title: 'Rademacher & Enflo type',
    subtitle: 'Rademacher 型与 Enflo 型的一致性',
    area: '泛函分析',
    summary:
      '在 1 ≤ p ≤ 2 时，比较 Banach 空间的 Rademacher 型与 Enflo 型常数，同时证明两侧常数界。对应原题 theorem_1_1。',
    declaration: 'theorem theorem_1_1',
    en: {
      subtitle: 'Rademacher type and Enflo type coincide',
      area: 'Functional analysis',
      summary:
        'For 1 ≤ p ≤ 2, compares the Rademacher type and Enflo type constants of Banach spaces and proves the bounds in both directions. Corresponds to theorem_1_1.',
    },
  },
  annals_unit_conjecture: {
    title: 'Unit conjecture',
    subtitle: '群环单位猜想',
    area: '代数',
    summary: '构造无挠群中的群环非平凡单位，对应原题 theorem_A。原始结果归属于 DeepScientist + GPT-5.6。',
    declaration: 'theorem theorem_A',
    en: {
      subtitle: 'A nontrivial unit in a group ring',
      area: 'Algebra',
      summary:
        'Constructs a nontrivial unit in the group ring of a torsion-free group, theorem_A of the statement. The original result is credited to DeepScientist + GPT-5.6.',
    },
  },
  annals_fractional_expectation_thresholds: {
    title: 'Fractional expectation thresholds',
    subtitle: '分数期望阈值',
    area: '概率组合',
    summary: '证明上闭集合族的分数期望阈值界，包括通用常数 K 和原题 theorem_1_1。档案保留完整提交包及官方验收记录。',
    declaration: 'theorem theorem_1_1',
    en: {
      subtitle: 'Threshold bounds for up-closed families',
      area: 'Probabilistic combinatorics',
      summary:
        'Proves the fractional expectation threshold bound for up-closed families, including the universal constant K and theorem_1_1. The archive keeps the full submission package and its official result.',
    },
  },
  dimitrov: {
    title: 'Dimitrov',
    subtitle: '代数整数的 house 下界',
    area: '数论',
    summary: '证明非零且非单位根代数整数的 house 下界。档案保留最终提交包及官方验收记录。',
    declaration: 'theorem dimitrov',
    en: {
      subtitle: 'A lower bound for the house of algebraic integers',
      area: 'Number theory',
      summary:
        'Proves the lower bound for the house of an algebraic integer that is nonzero and not a root of unity. The archive keeps the final submission package and its official result.',
    },
  },
  hopf_rinow: {
    title: 'Hopf–Rinow',
    subtitle: '测地完备与度量完备',
    area: '微分几何',
    summary: '在原题的黎曼流形条件下，证明测地完备与度量完备的等价性。档案保留最终提交包及官方验收记录。',
    declaration: 'theorem hopf_rinow',
    en: {
      subtitle: 'Geodesic and metric completeness',
      area: 'Riemannian geometry',
      summary:
        'Under the Riemannian manifold hypotheses of the statement, proves that geodesic completeness and metric completeness are equivalent. The archive keeps the final submission package and its official result.',
    },
  },
  annals_improved_bounds_sunflower_lemma: {
    title: 'Sunflower lemma',
    subtitle: '向日葵引理的改进界',
    area: '组合数学',
    summary:
      '证明原题 theorem_1_4 中关于集合族规模与向日葵存在性的改进界。证明沿用已保存的同题工作，经继续运行和独立审阅后提交。',
    declaration: 'theorem theorem_1_4',
    en: {
      subtitle: 'Improved bounds for the sunflower lemma',
      area: 'Combinatorics',
      summary:
        'Proves the improved bound relating family size to the existence of a sunflower in theorem_1_4. The proof reuses saved work on the same problem, followed by continuation and independent review.',
    },
  },
  annals_lorentzian_polynomials: {
    title: 'Lorentzian polynomials',
    subtitle: 'Lorentzian 多项式',
    area: '代数组合',
    summary:
      '证明严格 Lorentzian 多项式的闭包等于 Lorentzian 多项式集合，对应原题 theorem_2_25。结果来自已有研究的继续运行。',
    declaration: 'theorem theorem_2_25',
    en: {
      subtitle: 'Closure of strictly Lorentzian polynomials',
      area: 'Algebraic combinatorics',
      summary:
        'Proves that the closure of strictly Lorentzian polynomials is the set of Lorentzian polynomials, theorem_2_25. The result comes from a continuation of earlier research.',
    },
  },
  annals_optimal_moebius: {
    title: 'Optimal paper Möbius band',
    subtitle: '纸带 Möbius 环的长宽比下界',
    area: '几何',
    summary: '在原题的等距嵌入条件下证明纸带 Möbius 环的长宽比下界，对应 theorem_1_1。结果来自已有研究的继续运行。',
    declaration: 'theorem theorem_1_1',
    en: {
      subtitle: 'An aspect-ratio bound for paper Möbius bands',
      area: 'Geometry',
      summary:
        'Proves the aspect-ratio lower bound for a paper Möbius band under the archived isometric embedding hypotheses, theorem_1_1. The result comes from a continuation of earlier research.',
    },
  },
  annals_algebraic_integers: {
    title: 'Algebraic integers',
    subtitle: '代数整数：λ_SSS 的上界',
    area: '代数数论',
    summary: '证明原题中的 λ_SSS < 1.89831，对应 theorem_1_1。结果来自已有研究的继续运行，档案保留原始证明与官方回复。',
    declaration: 'theorem theorem_1_1',
    en: {
      subtitle: 'An upper bound for λ_SSS',
      area: 'Algebraic number theory',
      summary:
        'Proves λ_SSS < 1.89831, theorem_1_1 of the archived statement. The result comes from a continuation of earlier research, with the original proof and official response preserved.',
    },
  },
  szemeredi: {
    title: 'Szemerédi',
    subtitle: '正上密度集合中的等差数列',
    area: '组合数学',
    summary: '正上密度的自然数集合包含任意长等差数列。当前档案记录研究过程，尚未获得官方验收。',
    declaration: 'theorem szemeredi',
    en: {
      subtitle: 'Arithmetic progressions in sets of positive upper density',
      area: 'Combinatorics',
      summary:
        'A set of natural numbers with positive upper density contains arbitrarily long arithmetic progressions. This archive records the research process; it has no official acceptance yet.',
    },
  },
};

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
