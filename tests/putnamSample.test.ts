import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { comparisonReport } from '../scripts/mathematics/compareMathRuns';
import { samplePutnamRuns } from '../scripts/mathematics/samplePutnamRuns';
import { PUTNAM_BENCH_REPOSITORY_URL, PUTNAM_BENCH_SOURCE_COMMIT } from '../src/math/putnamBench';
import { getLeanTaskEnvironment } from '../src/math/leanTaskEnvironment';
import { canonicalMathJson, mathDigest } from '../src/math/mathRuntimeIo';
import * as inspection from '../src/solver/inspection';
import { buildTokenBudget } from '../src/solver/usageBudget';
import { historicalModulePlan, type HistoricalPlan as Plan } from './helpers/comparisonPlan';
import { nativeReport } from './helpers/historicalReportNative';

const directories: string[] = [];
const temporary = () => {
  const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'math-putnam-sample-'));
  directories.push(directory);
  return directory;
};
const read = (file: string) => JSON.parse(fs.readFileSync(file, 'utf8'));
const rewrite = (file: string, value: unknown) => fs.writeFileSync(file, JSON.stringify(value));

afterEach(() => {
  vi.restoreAllMocks();
  for (const directory of directories.splice(0)) fs.rmSync(directory, { recursive: true, force: true });
});

function archivedSample() {
  const directory = temporary();
  const output = path.join(directory, 'sample');
  const environment = getLeanTaskEnvironment('mathlib');
  const problems = ['putnam_1962_a1', 'putnam_1987_b2', 'putnam_2001_a3'].map((id, index) => ({
    id,
    source: `import Mathlib\n\ntheorem ${id} (n : Nat) : n + ${index} = n + ${index} := by\n  sorry\n`,
  }));
  const plans: Plan[] = [];
  const sample = {
    schema: 'theorem-os.putnambench-sample.v1',
    repositoryUrl: PUTNAM_BENCH_REPOSITORY_URL,
    sourceCommit: PUTNAM_BENCH_SOURCE_COMMIT,
    selection: {
      algorithm: 'sha256-seed-nul-id-v1',
      seed: 'frozen-sample',
      count: 3,
      eligibleCount: 5,
      poolDigest: mathDigest('five eligible problems'),
    },
    environment: {
      toolchain: environment.toolchain,
      mathlibRevision: environment.mathlibRevision!,
      digest: environment.dependencyDigest,
    },
    excludedCounts: {},
    problems: problems.map(({ id, source }) => {
      const comparisonDirectory = path.join(output, id);
      const plan: Plan = {
        ...historicalModulePlan(comparisonDirectory),
        dataset: 'putnambench',
        problem: id,
        sourceCommit: PUTNAM_BENCH_SOURCE_COMMIT,
        sourceProblem: {
          repositoryUrl: PUTNAM_BENCH_REPOSITORY_URL,
          sourceRelativePath: `lean4/src/${id}.lean`,
          sourceSha256: mathDigest(source),
          toolchain: environment.toolchain,
          mathlibRevision: environment.mathlibRevision!,
          environmentDigest: environment.dependencyDigest,
        },
      };
      plans.push(plan);
      for (const job of plan.jobs) fs.mkdirSync(path.dirname(job.output), { recursive: true });
      const planText = JSON.stringify(plan);
      fs.writeFileSync(path.join(comparisonDirectory, 'comparison.json'), planText);
      return {
        id,
        sourceRelativePath: plan.sourceProblem!.sourceRelativePath,
        sourceSha256: plan.sourceProblem!.sourceSha256,
        theoremNames: [id],
        comparisonDirectory,
        comparisonDigest: mathDigest(planText),
      };
    }),
    configuration: plans[0].configuration,
    buildDigest: plans[0].buildDigest,
    runtimeEnvironmentDigest: plans[0].environmentDigest,
    moduleExperimentDigest: mathDigest(canonicalMathJson(plans[0].moduleExperiment)),
  };
  const sampleFile = path.join(output, 'sample.json');
  rewrite(sampleFile, sample);
  const log = vi.spyOn(console, 'log').mockImplementation(() => {});
  return { directory, output, sampleFile, sample, problems, plans, log };
}

function recordedRun(plan: Plan, job: Plan['jobs'][number], source: string, totalTokens: number) {
  const workers = Array.from({ length: plan.configuration.workers }, (_, index) => ({
    id: `worker-${index}`,
    role: index === 0 ? 'lead' : 'researcher',
    phase: 'finished',
    worktree: path.dirname(job.output),
    turns: 1,
    usage: { totalTokens: totalTokens / plan.configuration.workers },
    usageAccounting: { startedTurns: 1, reportedTurns: 1, pending: false, incomplete: false },
  }));
  return {
    state: {
      schema: 'deepscientist.math.solver.v1',
      runId: job.output,
      problem: {
        kind: 'lean-task',
        receiptDigest: job.receiptDigest,
        contract: { formalStatement: source },
        targets: [],
      },
      taskDigest: plan.taskDigest,
      buildDigest: plan.buildDigest,
      environmentDigest: plan.environmentDigest,
      ...(plan.knowledge ? { knowledgeDigest: plan.knowledge.digest } : {}),
      evaluatorDigest: mathDigest('host-default'),
      methodDigest: job.methodDigest,
      model: plan.configuration.model,
      effort: plan.configuration.effort,
      workerCount: plan.configuration.workers,
      coordination: 'cooperative',
      worktree: path.dirname(job.output),
      phase: 'finished',
      turns: workers.length,
      workers,
      solveStartedAt: 100,
      solveFinishedAt: 200 + totalTokens,
      tokenBudget: buildTokenBudget(plan.configuration.maxTotalTokens!, workers as never),
    },
    result: { status: 'limit_reached' },
  };
}

describe('historical PutnamBench sample reports', () => {
  it.runIf(process.env.THEOREMOS_TEST_BINARY)(
    'writes and verifies the aggregate through the installed Rust sample command',
    async () => {
      const context = archivedSample();
      const native = (phase: string) => nativeReport('sample-putnam', phase, context.output);
      await samplePutnamRuns(['--phase', 'report', '--directory', context.output]);
      const file = path.join(context.output, 'report.json'),
        original = read(file);
      expect(native('check-report').freshness).toBe('current');
      expect(native('report')).toMatchObject({ plannedRuns: 12, missingResults: 12, problems: 3, invokesModel: false });
      const current = read(file);
      expect(current.totals).toEqual(original.totals);
      expect(current.runs).toEqual(original.runs);
      for (const [i, p] of current.problems.entries()) {
        const { generatedAt, reportHash, ...body } = p.report;
        const { generatedAt: _time, reportHash: _hash, ...expected } = original.problems[i].report;
        expect(body).toEqual(expected);
        expect(reportHash).toBe(mathDigest(canonicalMathJson({ ...body, generatedAt })));
      }
      const snapshot = fs.readFileSync(file, 'utf8');
      expect(native('check-report').freshness).toBe('current');
      expect(fs.readFileSync(file, 'utf8')).toBe(snapshot);
      const child = context.sample.problems[0];
      fs.appendFileSync(path.join(child.comparisonDirectory, 'comparison.json'), '\n');
      expect(() => native('check-report')).toThrow('putnam_sample_plan_changed');
      expect(fs.readFileSync(file, 'utf8')).toBe(snapshot);
    },
  );
  it('checks saved child report freshness offline without replacing reports or creating history', async () => {
    const context = archivedSample();
    await samplePutnamRuns(['--phase', 'report', '--directory', context.output]);
    const files = [
      path.join(context.output, 'report.json'),
      ...context.sample.problems.map(problem => path.join(problem.comparisonDirectory, 'report.json')),
    ];
    const before = files.map(file => fs.readFileSync(file));
    await samplePutnamRuns(['--phase', 'check-report', '--directory', context.output]);
    const checked = JSON.parse(String(context.log.mock.calls.at(-1)![0]));
    expect(checked).toMatchObject({
      schema: 'theoremos.putnambench-report-freshness.v1',
      freshness: 'current',
      invokesModel: false,
    });
    expect(checked.problems).toHaveLength(3);
    expect(checked.problems.every(problem => problem.report.freshness === 'current')).toBe(true);
    expect(files.map(file => fs.readFileSync(file))).toEqual(before);
    expect(files.some(file => fs.existsSync(`${file}.history`))).toBe(false);
    const childFile = files[1],
      { reportHash: _hash, ...child } = read(childFile);
    child.generatedAt++;
    fs.writeFileSync(childFile, JSON.stringify({ ...child, reportHash: mathDigest(canonicalMathJson(child)) }));
    await samplePutnamRuns(['--phase', 'check-report', '--directory', context.output]);
    const changed = JSON.parse(String(context.log.mock.calls.at(-1)![0]));
    expect(changed.freshness).toBe('stale');
    expect(changed.problems.every(problem => problem.report.freshness === 'current')).toBe(true);
  });

  it("reports all twelve missing attempts and preserves null costs and each problem's planned pairs", async () => {
    const context = archivedSample();
    expect(await samplePutnamRuns(['--phase', 'report', '--directory', context.output])).toBe(0);
    const report = read(path.join(context.output, 'report.json'));
    expect(report).toMatchObject({ official: false, evidence: 'recorded-not-replayed' });
    expect(report.runs).toHaveLength(12);
    expect(new Set(report.runs.map(run => run.problem)).size).toBe(3);
    for (const run of report.runs)
      expect(run).toMatchObject({ status: 'missing', accepted: false, totalTokens: null, solveWallMs: null });
    for (const total of report.totals) expect(total).toMatchObject({ planned: 3, accepted: 0, missingTokenRuns: 3 });
    expect(report.pairedComparisons).toBeUndefined();
    for (const problem of report.problems) {
      expect(problem.report.problem).toBe(problem.problem);
      expect(problem.report.pairedComparisons).toHaveLength(3);
      for (const pair of problem.report.pairedComparisons)
        expect(pair).toMatchObject({
          plannedPairs: 1,
          observedPairs: 0,
          incompletePairs: 1,
          tokenPairs: 0,
          meanTokenDelta: null,
          timePairs: 0,
          meanSolveWallDeltaMs: null,
        });
    }
  });

  it('pairs matching arms only within a problem even when other problems reuse repetition one', async () => {
    const context = archivedSample();
    const recorded = new Map<string, ReturnType<typeof recordedRun>>();
    for (const [index, plan] of context.plans.entries()) {
      const source = context.problems.find(problem => problem.id === plan.problem)!.source;
      const jobs = index === 0 ? [plan.jobs[0]] : index === 1 ? [plan.jobs[1]] : plan.jobs.slice(0, 2);
      for (const job of jobs) {
        fs.writeFileSync(job.output, '{}');
        recorded.set(job.output, recordedRun(plan, job, source, job.arm === 'default' ? 100 : 200));
      }
    }
    vi.spyOn(inspection, 'readRunInspection').mockImplementation(file => {
      const result = recorded.get(file);
      if (!result) throw new Error('missing_fixture_result');
      return result as never;
    });
    await samplePutnamRuns(['--phase', 'report', '--directory', context.output]);
    const report = read(path.join(context.output, 'report.json'));
    expect(report.runs.filter(run => run.totalTokens !== null)).toHaveLength(4);
    for (const item of report.problems.slice(0, 2))
      expect(item.report.pairedComparisons[0]).toMatchObject({
        plannedPairs: 1,
        observedPairs: 0,
        incompletePairs: 1,
        tokenPairs: 0,
        meanTokenDelta: null,
      });
    expect(report.problems[2].report.pairedComparisons[0]).toMatchObject({
      plannedPairs: 1,
      observedPairs: 1,
      incompletePairs: 0,
      tokenPairs: 1,
      meanTokenDelta: 100,
    });
    expect(report.pairedComparisons).toBeUndefined();
  });

  it.each(['source', 'count', 'eligible-count', 'target', 'directory'])(
    'rejects a modified sample %s identity',
    async field => {
      const context = archivedSample();
      if (field === 'source') context.sample.problems[0].sourceSha256 = mathDigest('different source');
      if (field === 'count') context.sample.selection.count = 2;
      if (field === 'eligible-count') context.sample.selection.eligibleCount = 2;
      if (field === 'target') context.sample.problems[0].theoremNames = [context.sample.problems[1].id];
      if (field === 'directory')
        context.sample.problems[0].comparisonDirectory = context.sample.problems[1].comparisonDirectory;
      rewrite(context.sampleFile, context.sample);
      await expect(samplePutnamRuns(['--phase', 'report', '--directory', context.output])).rejects.toThrow(
        'putnam_sample_identity_mismatch',
      );
    },
  );

  it('rejects changed child plan bytes before reading run results', async () => {
    const context = archivedSample(),
      problem = context.sample.problems[0];
    fs.appendFileSync(path.join(problem.comparisonDirectory, 'comparison.json'), '\n');
    const inspect = vi.spyOn(inspection, 'readRunInspection');
    await expect(samplePutnamRuns(['--phase', 'report', '--directory', context.output])).rejects.toThrow(
      'putnam_sample_plan_changed',
    );
    expect(inspect).not.toHaveBeenCalled();
  });

  it('rejects a child source change even if its summary digest is updated', async () => {
    const context = archivedSample(),
      problem = context.sample.problems[0],
      plan = context.plans[0];
    const file = path.join(problem.comparisonDirectory, 'comparison.json');
    plan.sourceProblem!.sourceSha256 = mathDigest('different source');
    rewrite(file, plan);
    problem.comparisonDigest = mathDigest(fs.readFileSync(file));
    rewrite(context.sampleFile, context.sample);
    await expect(samplePutnamRuns(['--phase', 'report', '--directory', context.output])).rejects.toThrow(
      'putnam_sample_identity_mismatch',
    );
  });

  it('rejects replacing a child directory with a symbolic link', async () => {
    const context = archivedSample(),
      original = context.sample.problems[0].comparisonDirectory;
    const replacement = path.join(context.directory, 'replaced-problem');
    fs.renameSync(original, replacement);
    fs.symlinkSync(replacement, original, 'dir');
    await expect(samplePutnamRuns(['--phase', 'report', '--directory', context.output])).rejects.toThrow(
      'math_path_invalid',
    );
  });

  it.each([
    ['--seed', 'new-seed'],
    ['--count', '1'],
    ['--provider', 'profile'],
  ])('freezes sample option %s during report', async (flag, value) => {
    const directory = temporary();
    await expect(samplePutnamRuns(['--phase', 'report', '--directory', directory, flag, value])).rejects.toThrow(
      'Sample options are frozen',
    );
  });
  it('rejects runtime evidence from another Putnam source instead of accepting a matching arm', async () => {
    const context = archivedSample(),
      plan = context.plans[0],
      job = plan.jobs[0];
    fs.writeFileSync(job.output, '{}');
    vi.spyOn(inspection, 'readRunInspection').mockReturnValue(
      recordedRun(plan, job, 'different formal statement', 100) as never,
    );
    expect(comparisonReport(context.sample.problems[0].comparisonDirectory, plan).runs[0]).toMatchObject({
      status: 'invalid',
      accepted: false,
      totalTokens: null,
      error: 'comparison_putnam_source_identity_mismatch',
    });
  });
});
