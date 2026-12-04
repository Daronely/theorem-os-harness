import fs from 'node:fs';
import path from 'node:path';
import { comparisonOrder, type comparisonReport } from '../../scripts/mathematics/compareMathRuns';
import { describeModuleExperiment, moduleExperimentSchema } from '../../scripts/mathematics/moduleExperiment';
import { mathDigest } from '../../src/math/mathRuntimeIo';
import { IMO2026_SOURCE_COMMIT } from '../../src/math/imo2026Adapter';

export type HistoricalPlan = Parameters<typeof comparisonReport>[1];
export const historicalModuleExperiment = () =>
  moduleExperimentSchema.parse(
    JSON.parse(fs.readFileSync(new URL('../../examples/components/module-experiment.json', import.meta.url), 'utf8')),
  );

export function comparisonPlan(directory: string, repetitions = 1): HistoricalPlan {
  const configuration = {
    model: 'fixture',
    effort: 'high',
    method: 'direct',
    scheduler: 'plan',
    workers: 4,
    repetitions,
    maxTurns: 20,
    maxRunSeconds: 600,
    maxTurnSeconds: 180,
    maxTotalTokens: 30000,
  };
  return {
    schema: 'deepscientist.math.comparison.v1',
    dataset: 'imo2026',
    problem: 'imo2026_q1',
    sourceCommit: IMO2026_SOURCE_COMMIT,
    taskDigest: mathDigest('task'),
    buildDigest: mathDigest('build'),
    environmentDigest: mathDigest('environment'),
    configuration,
    jobs: comparisonOrder(repetitions).map(job => {
      const attempt = path.join(directory, `${job.repetition}-${job.arm}`);
      return {
        ...job,
        launch: path.join(attempt, 'launch.json'),
        launchDigest: mathDigest('launch'),
        output: path.join(attempt, 'result.json'),
        receiptDigest: mathDigest('receipt'),
        methodDigest: mathDigest('method'),
      };
    }),
  };
}

export function historicalModulePlan(directory: string, repetitions = 1): HistoricalPlan {
  const plan = comparisonPlan(directory, repetitions);
  const moduleExperiment = historicalModuleExperiment();
  const variants = describeModuleExperiment(moduleExperiment, plan.configuration.workers);
  return {
    ...plan,
    moduleExperiment,
    jobs: comparisonOrder(
      repetitions,
      variants.map(variant => variant.id),
    ).map(job => {
      const variant = variants.find(variant => variant.id === job.arm)!;
      const attempt = path.join(directory, `${job.repetition}-${job.arm}`);
      return {
        ...job,
        launch: path.join(attempt, 'launch.json'),
        launchDigest: mathDigest('launch'),
        output: path.join(attempt, 'result.json'),
        receiptDigest: mathDigest('receipt'),
        methodDigest: variant.methodDigest,
        modulePlan: path.join(attempt, 'module-plan.json'),
        modulePlanDigest: mathDigest(JSON.stringify(variant.plan)),
      };
    }),
  };
}

export function historicalSkillBaseline(plan: HistoricalPlan, loading: 'native' | 'file') {
  const skill = { name: 'theoremos-research', digest: mathDigest('frozen skill'), loading };
  return {
    ...plan,
    skillBaseline: skill,
    jobs: plan.jobs.map(job => (job.arm === 'single' ? { ...job, arm: 'skill', researchSkill: skill } : job)),
  };
}
