#!/usr/bin/env bun
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { z } from 'zod';
import { parseFlags, required } from './arguments';
import {
  comparisonReport,
  comparisonReportFreshness,
  comparisonTotals,
  writeComparisonReport,
} from './compareMathRuns';
import { PUTNAM_BENCH_REPOSITORY_URL, PUTNAM_BENCH_SOURCE_COMMIT } from '../../src/math/putnamBench';
import { canonicalMathJson, mathDigest, readMathJson, readMathText } from '../../src/math/mathRuntimeIo';
import { assertMathCanonicalPath, isMathPathWithin } from '../../src/math/paths';
import { assertExperimentKnowledge, experimentKnowledgeSchema } from './experimentKnowledge';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const hash = z.string().regex(/^[0-9a-f]{64}$/u);
const problemId = z.string().regex(/^putnam_[0-9]{4}_[ab][1-6]$/u);
const manifestSchema = z
  .object({
    schema: z.literal('theorem-os.putnambench-sample.v1'),
    repositoryUrl: z.literal(PUTNAM_BENCH_REPOSITORY_URL),
    sourceCommit: z.literal(PUTNAM_BENCH_SOURCE_COMMIT),
    selection: z
      .object({
        algorithm: z.literal('sha256-seed-nul-id-v1'),
        seed: z.string().min(1).max(128),
        count: z.number().int().min(1).max(20),
        poolDigest: hash,
        eligibleCount: z.number().int().positive(),
      })
      .strict(),
    environment: z
      .object({ toolchain: z.string().min(1), mathlibRevision: z.string().regex(/^[0-9a-f]{40}$/u), digest: hash })
      .strict(),
    excludedCounts: z.record(z.number().int().nonnegative()),
    configuration: z.record(z.unknown()),
    buildDigest: hash,
    runtimeEnvironmentDigest: hash,
    moduleExperimentDigest: hash,
    knowledge: experimentKnowledgeSchema.optional(),
    problems: z
      .array(
        z
          .object({
            id: problemId,
            sourceRelativePath: z.string(),
            sourceSha256: hash,
            theoremNames: z.array(problemId).length(1),
            comparisonDirectory: z.string(),
            comparisonDigest: hash,
          })
          .strict(),
      )
      .min(1)
      .max(20),
  })
  .strict();
const prepareOptions = [
  'repo',
  'count',
  'seed',
  'build-manifest',
  'module-experiment',
  'provider',
  'model',
  'effort',
  'workers',
  'repetitions',
  'max-turns',
  'max-run-seconds',
  'max-turn-seconds',
  'max-total-tokens',
  'evaluator-timeout-seconds',
  'proof-environment-cache-dir',
  'knowledge-base',
  'knowledge-mode',
];
type ComparisonPlan = Parameters<typeof comparisonReport>[1];

export async function samplePutnamRuns(argv: string[]): Promise<number> {
  const flags = parseFlags(argv, ['phase', 'directory', ...prepareOptions]);
  if (flags.has('help')) {
    console.log(
      'Usage: theorem-os sample-putnam --phase report|check-report --directory DIR\n' +
        'Prepare legacy samples from their pinned historical TheoremOS revision.',
    );
    return 0;
  }
  const phase = required(flags, 'phase');
  if (!['prepare', 'report', 'check-report'].includes(phase))
    throw new Error('sample-putnam supports only --phase prepare, report or check-report');
  if (phase === 'prepare')
    throw new Error('Prepare legacy PutnamBench comparisons from their pinned historical TheoremOS revision.');
  const directory = path.resolve(required(flags, 'directory'));
  assertMathCanonicalPath(directory);
  if (isMathPathWithin(root, directory)) throw new Error('Keep PutnamBench experiments outside the source checkout.');
  const sampleFile = path.join(directory, 'sample.json');
  if (prepareOptions.some(key => flags.has(key)))
    throw new Error('Sample options are frozen; report only accepts --directory.');
  const sample = manifestSchema.parse(readMathJson(sampleFile));
  assertExperimentKnowledge(directory, sample.knowledge);
  if (
    sample.selection.count !== sample.problems.length ||
    sample.selection.eligibleCount < sample.selection.count ||
    new Set(sample.problems.map(problem => problem.id)).size !== sample.problems.length
  )
    throw new Error('putnam_sample_identity_mismatch');
  const observations = sample.problems.map(problem => {
    const comparisonDirectory = path.join(directory, problem.id);
    if (
      problem.comparisonDirectory !== comparisonDirectory ||
      problem.sourceRelativePath !== `lean4/src/${problem.id}.lean` ||
      problem.theoremNames[0] !== problem.id
    )
      throw new Error('putnam_sample_identity_mismatch');
    const planFile = path.join(comparisonDirectory, 'comparison.json');
    assertMathCanonicalPath(planFile);
    const planText = readMathText(planFile);
    if (mathDigest(planText) !== problem.comparisonDigest) throw new Error('putnam_sample_plan_changed');
    const plan = JSON.parse(planText) as ComparisonPlan;
    if (
      plan.dataset !== 'putnambench' ||
      plan.problem !== problem.id ||
      plan.sourceCommit !== sample.sourceCommit ||
      plan.sourceProblem?.sourceSha256 !== problem.sourceSha256 ||
      plan.sourceProblem.toolchain !== sample.environment.toolchain ||
      plan.sourceProblem.mathlibRevision !== sample.environment.mathlibRevision ||
      plan.sourceProblem.environmentDigest !== sample.environment.digest ||
      canonicalMathJson(plan.configuration) !== canonicalMathJson(sample.configuration) ||
      plan.buildDigest !== sample.buildDigest ||
      plan.environmentDigest !== sample.runtimeEnvironmentDigest ||
      plan.knowledge?.digest !== sample.knowledge?.digest ||
      plan.knowledge?.format !== sample.knowledge?.format ||
      plan.knowledge?.mode !== sample.knowledge?.mode ||
      mathDigest(canonicalMathJson(plan.moduleExperiment)) !== sample.moduleExperimentDigest
    )
      throw new Error('putnam_sample_identity_mismatch');
    const reportFile = path.join(comparisonDirectory, 'report.json');
    return { problem: problem.id, reportFile, comparisonDirectory, plan };
  });
  if (phase === 'check-report') {
    const saved = readMathJson(path.join(directory, 'report.json')) as Record<string, unknown>;
    const { reportHash, ...body } = saved;
    const problems = observations.map(item => ({
      problem: item.problem,
      reportFile: item.reportFile,
      report: comparisonReportFreshness(
        item.comparisonDirectory,
        item.plan,
        readMathJson(item.reportFile) as Record<string, unknown>,
      ),
    }));
    const savedProblems = Array.isArray(saved.problems)
      ? (saved.problems as { problem: string; report?: { reportHash?: string } }[])
      : [];
    const childChanged = observations.some(item => {
      const child = readMathJson(item.reportFile) as Record<string, unknown>;
      return savedProblems.find(previous => previous.problem === item.problem)?.report?.reportHash !== child.reportHash;
    });
    const freshness =
      saved.schema !== 'theorem-os.putnambench-sample-report.v1' ||
      (typeof reportHash === 'string' && reportHash !== mathDigest(canonicalMathJson(body)))
        ? 'invalid'
        : typeof reportHash !== 'string'
          ? 'unknown'
          : childChanged ||
              savedProblems.length !== observations.length ||
              problems.some(item => item.report.freshness !== 'current')
            ? 'stale'
            : 'current';
    console.log(
      JSON.stringify({
        schema: 'theoremos.putnambench-report-freshness.v1',
        evidence: 'recorded-not-replayed',
        freshness,
        problems,
        invokesModel: false,
      }),
    );
    return 0;
  }
  const reports = observations.map(item => {
    const report = comparisonReport(item.comparisonDirectory, item.plan);
    writeComparisonReport(item.reportFile, report);
    return { problem: item.problem, reportFile: item.reportFile, report };
  });
  // Pair strategies only inside a problem; repetitions from different problems are not interchangeable.
  const runs = reports.flatMap(({ problem, report }) => report.runs.map(run => ({ problem, ...run })));
  const names = reports[0].report.totals.map(total => total.arm);
  const reportFile = path.join(directory, 'report.json');
  const report = {
    schema: 'theorem-os.putnambench-sample-report.v1',
    generatedAt: Date.now(),
    official: false,
    evidence: 'recorded-not-replayed',
    selection: sample.selection,
    repositoryUrl: sample.repositoryUrl,
    sourceCommit: sample.sourceCommit,
    environment: sample.environment,
    configuration: sample.configuration,
    ...(sample.knowledge ? { knowledge: sample.knowledge } : {}),
    totals: comparisonTotals(runs, names),
    problems: reports,
    runs,
  };
  writeComparisonReport(reportFile, { ...report, reportHash: mathDigest(canonicalMathJson(report)) });
  console.log(
    JSON.stringify({
      reportFile,
      problems: reports.length,
      plannedRuns: runs.length,
      missingResults: runs.filter(run => run.status === 'missing').length,
      invokesModel: false,
    }),
  );
  return 0;
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  samplePutnamRuns(process.argv.slice(2))
    .then(code => {
      process.exitCode = code;
    })
    .catch(error => {
      console.error(error instanceof Error ? error.message : String(error));
      process.exitCode = 1;
    });
}
