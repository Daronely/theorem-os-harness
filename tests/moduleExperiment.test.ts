import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { afterEach, describe, expect, it } from 'vitest';
import { compareMathRuns, comparisonOrder, comparisonReport } from '../scripts/mathematics/compareMathRuns';
import {
  describeModuleExperiment,
  moduleExperimentPairs,
  moduleExperimentSchema,
} from '../scripts/mathematics/moduleExperiment';
import { runSolver } from '../src/solver/run';
import { historicalModuleExperiment as example, historicalModulePlan } from './helpers/comparisonPlan';
import { expectNativeComparison } from './helpers/historicalReportNative';

const root = fileURLToPath(new URL('..', import.meta.url));
const directories: string[] = [];
const temporary = () => {
  const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'math-module-experiment-'));
  directories.push(directory);
  return directory;
};
afterEach(() => {
  for (const directory of directories.splice(0)) fs.rmSync(directory, { recursive: true, force: true });
});

function archivedPlan(repetitions = 1) {
  const directory = temporary();
  const plan = historicalModulePlan(directory, repetitions);
  fs.writeFileSync(path.join(directory, 'comparison.json'), JSON.stringify(plan));
  return { directory, plan };
}

describe('module experiment definitions', () => {
  it('reports actual changed versions, including combined scheduling and rule injection', () => {
    const experiment = moduleExperimentSchema.parse(example());
    expect(describeModuleExperiment(experiment, 4).map(variant => [variant.id, variant.changedComponents])).toEqual([
      ['default', []],
      ['essential-context', ['M4']],
      ['critical-path', ['M3', 'M5']],
      ['construction-rule', ['M1', 'M4']],
    ]);
    expect(comparisonOrder(2, ['a', 'b', 'c']).map(job => job.arm)).toEqual(['a', 'b', 'c', 'b', 'c', 'a']);
  });

  it.each(['unknown-baseline', 'duplicate-id', 'path-id', 'extra-field', 'one-variant', 'M2-rule'])(
    'rejects malformed experiment %s',
    kind => {
      const value = example();
      if (kind === 'unknown-baseline') value.baseline = 'absent';
      if (kind === 'duplicate-id') value.variants[1].id = value.variants[0].id;
      if (kind === 'path-id') value.variants[1].id = '../outside';
      if (kind === 'extra-field') Object.assign(value.variants[1], { evaluator: 'skip' });
      if (kind === 'one-variant') value.variants = value.variants.slice(0, 1);
      if (kind === 'M2-rule') Object.assign(value.variants[3].plan.custom[0], { slot: 'M2' });
      expect(moduleExperimentSchema.safeParse(value).success).toBe(false);
    },
  );

  it('rejects aliases and disabled rules that produce the same effective configuration', () => {
    const experiment = moduleExperimentSchema.parse(example());
    experiment.variants = [experiment.variants[0], experiment.variants[3]];
    experiment.variants[1].plan.custom[0].enabled = false;
    expect(() => describeModuleExperiment(experiment, 4)).toThrow('duplicate_effective_configuration');
  });
});

describe('paired module evidence', () => {
  it('keeps missing attempts in acceptance differences and never invents missing costs', () => {
    const experiment = moduleExperimentSchema.parse(example());
    experiment.variants = experiment.variants.slice(0, 2);
    const base = (repetition: number, accepted: boolean, totalTokens: number | null, status = 'evaluated_failed') => ({
      arm: 'default',
      repetition,
      accepted,
      totalTokens,
      status,
      solveWallMs: 100,
    });
    const treatment = (
      repetition: number,
      accepted: boolean,
      totalTokens: number | null,
      status = 'evaluated_failed',
    ) => ({
      ...base(repetition, accepted, totalTokens, status),
      arm: 'essential-context',
      solveWallMs: 120,
    });
    const [paired] = moduleExperimentPairs(experiment, [
      base(1, true, 1000, 'evaluated_passed'),
      base(2, false, 200),
      treatment(2, true, 300, 'evaluated_passed'),
      base(3, true, null, 'evaluated_passed'),
      { ...treatment(3, false, 400), solveWallMs: null },
      base(4, false, null, 'invalid'),
      treatment(4, false, null, 'unfinished'),
    ]);
    expect(paired).toMatchObject({
      plannedPairs: 4,
      observedPairs: 2,
      incompletePairs: 2,
      wins: 1,
      losses: 1,
      acceptanceRateDelta: -0.25,
      tokenPairs: 1,
      meanTokenDelta: 100,
      timePairs: 1,
      meanSolveWallDeltaMs: 20,
    });
    expect(paired.pairs[0]).toMatchObject({
      complete: false,
      treatmentStatus: 'missing',
      tokenDelta: null,
      solveWallDeltaMs: null,
    });
  });

  it('does not produce numerical savings from an unexecuted plan', async () => {
    const { directory, plan } = archivedPlan();
    const report = comparisonReport(directory, plan);
    expectNativeComparison(directory, report);
    expect(report.comparisonKind).toBe('module-plan');
    expect(report.totals).toHaveLength(4);
    for (const total of report.totals) expect(total).toMatchObject({ planned: 1, accepted: 0, missingTokenRuns: 1 });
    for (const pair of report.pairedComparisons!)
      expect(pair).toMatchObject({
        plannedPairs: 1,
        observedPairs: 0,
        incompletePairs: 1,
        tokenPairs: 0,
        meanTokenDelta: null,
      });
  });

  it('preserves cancellation, skipped launches and batch failures without shrinking planned pairs', async () => {
    const { directory, plan } = archivedPlan();
    fs.writeFileSync(
      path.join(directory, 'batch.json'),
      JSON.stringify({
        interruptedBy: 'SIGINT',
        jobs: [
          { launch: plan.jobs[0].launch, status: 'cancelled', signal: 'SIGKILL', exitCode: null },
          { launch: plan.jobs[1].launch, status: 'skipped' },
          { launch: plan.jobs[2].launch, status: 'failed', error: 'spawn failed' },
        ],
      }),
    );
    const report = comparisonReport(directory, plan);
    expectNativeComparison(directory, report);
    expect(report.runs[0]).toMatchObject({
      status: 'missing',
      batchStatus: 'cancelled',
      signal: 'SIGKILL',
      batchError: null,
      accepted: false,
      totalTokens: null,
    });
    expect(report.runs[1]).toMatchObject({
      status: 'missing',
      batchStatus: 'skipped',
      signal: null,
      batchError: null,
      accepted: false,
      totalTokens: null,
    });
    expect(report.runs[2]).toMatchObject({ batchStatus: 'failed', batchError: 'spawn failed' });
    expect(report.runs[3]).toMatchObject({ batchStatus: null, signal: null, batchError: null });
    for (const pair of report.pairedComparisons!)
      expect(pair).toMatchObject({
        plannedPairs: 1,
        observedPairs: 0,
        incompletePairs: 1,
        tokenPairs: 0,
        meanTokenDelta: null,
      });
  });
});

describe('frozen module report identity', () => {
  it('rejects a dropped planned attempt instead of silently shrinking the denominator', async () => {
    const { directory, plan } = archivedPlan();
    plan.jobs.pop();
    expect(() => comparisonReport(directory, plan)).toThrow('comparison_module_plan_identity_mismatch');
  });

  it('rejects dropping an entire repetition instead of treating the smaller matrix as the original plan', async () => {
    const { directory, plan } = archivedPlan(2);
    plan.jobs = plan.jobs.filter((job: { repetition: number }) => job.repetition === 1);
    expect(() => comparisonReport(directory, plan)).toThrow('comparison_module_plan_identity_mismatch');
  });

  it('rejects changing a frozen suite during report or run', async () => {
    await expect(
      compareMathRuns(['--phase', 'report', '--directory', '/unused', '--module-experiment', '/unused.json']),
    ).rejects.toThrow('frozen during prepare');
  });
});

describe('CLI module-plan boundary', () => {
  it('validates a plan before creating a run or connecting to a provider', async () => {
    const directory = temporary(),
      file = path.join(directory, 'module-plan.json');
    fs.writeFileSync(file, JSON.stringify({ ...example().variants[0].plan, context: 'none' }));
    await expect(runSolver(['--module-plan', file], root)).rejects.toThrow();
    expect(fs.readdirSync(directory)).toEqual(['module-plan.json']);
  });

  it.each(['critical-path', 'continuation'])('rejects the retired %s scheduler for new runs', async scheduler => {
    await expect(runSolver(['--scheduler', scheduler], root)).rejects.toThrow('math_scheduler_retired');

    const directory = temporary(),
      file = path.join(directory, 'module-plan.json');
    fs.writeFileSync(file, JSON.stringify({ ...example().variants[0].plan, scheduler }));
    await expect(runSolver(['--module-plan', file], root)).rejects.toThrow('math_scheduler_retired');
    expect(fs.readdirSync(directory)).toEqual(['module-plan.json']);
  });

  it('rejects the removed lemma method', async () => {
    await expect(runSolver(['--module-plan', '/unused.json', '--method', 'lemma'], root)).rejects.toThrow(
      'invalid --method',
    );
  });
});
