import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { comparisonReport } from '../scripts/mathematics/compareMathRuns';
import * as inspection from '../src/solver/inspection';
import { mathDigest } from '../src/math/mathRuntimeIo';
import { configurableSolverModules } from '../src/solver/modules/custom';
import { solverMethodDigest } from '../src/solver/modules';
import type { ResearchHarnessIdentity } from '../src/runtime/researchHarness';
import type { SolverRunState } from '../src/solver/archive';
import { comparisonPlan, historicalModulePlan, type HistoricalPlan } from './helpers/comparisonPlan';
import { expectNativeComparison } from './helpers/historicalReportNative';

const roots: string[] = [];
afterEach(() => {
  vi.restoreAllMocks();
  for (const root of roots.splice(0)) fs.rmSync(root, { recursive: true, force: true });
});

function archivedHarness(id: ResearchHarnessIdentity['id'], moduleExperiment = false) {
  const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'comparison-harness-'));
  roots.push(directory);
  const agentHarness: ResearchHarnessIdentity = {
    id,
    executable: '/frozen-executable',
    executableDigest: mathDigest('executable'),
    profile: '/frozen-profile',
    configurationDigest: mathDigest('configuration'),
  };
  const plan: HistoricalPlan = {
    ...(moduleExperiment ? historicalModulePlan(directory) : comparisonPlan(directory)),
    agentHarness,
  };
  for (const job of plan.jobs) {
    const attempt = path.dirname(job.launch);
    job.agentHarness = { ...agentHarness, profile: path.join(attempt, 'harness') };
    const variant = plan.moduleExperiment?.variants.find(variant => variant.id === job.arm);
    if (!variant) continue;
    const base = configurableSolverModules(variant.plan, 'cooperative', plan.configuration.workers);
    const modules = { ...base, M1: { ...base.M1, version: base.M1.version + ':' + id + ':v1' } };
    job.methodDigest = solverMethodDigest(modules, 'cooperative');
  }
  fs.writeFileSync(path.join(directory, 'comparison.json'), JSON.stringify(plan));
  return { directory, plan };
}

describe('historical comparison harness identities', () => {
  it('does not count a different observed backend under the frozen comparison', () => {
    const { directory, plan } = archivedHarness('opencode');
    const states = new Map(
      plan.jobs.map(job => [
        job.output,
        {
          runId: job.output,
          phase: 'finished',
          problem: { receiptDigest: job.receiptDigest, targets: [] },
          taskDigest: plan.taskDigest,
          buildDigest: plan.buildDigest,
          environmentDigest: plan.environmentDigest,
          evaluatorDigest: mathDigest('host-default'),
          methodDigest: job.methodDigest,
          model: plan.configuration.model,
          effort: plan.configuration.effort,
          worktree: '/unused',
          turns: 0,
          usage: { totalTokens: 0 },
          tokenBudget: { maxTotalTokens: plan.configuration.maxTotalTokens },
          workerCount: job.arm === 'single' ? 1 : plan.configuration.workers,
          coordination: job.arm === 'cooperative' ? 'cooperative' : 'independent',
          ...(job.researchSkill ? { researchMode: 'skill', researchSkill: job.researchSkill } : {}),
          commonResearchSkill: job.commonResearchSkill,
          agentHarness: job.agentHarness,
        } as unknown as SolverRunState,
      ]),
    );
    vi.spyOn(inspection, 'readRunInspection').mockImplementation(output => ({
      stateFile: `${output}.runtime/state.json`,
      state: states.get(output)!,
      result: undefined,
      snapshot: undefined,
    }));
    expect(comparisonReport(directory, plan).runs[0].comparisonIdentityMatches).toBe(true);
    states.get(plan.jobs[0].output)!.agentHarness = { ...plan.jobs[0].agentHarness!, id: 'claude-code' };
    expect(comparisonReport(directory, plan).runs[0]).toMatchObject({
      accepted: false,
      comparisonIdentityMatches: false,
      error: 'comparison_harness_identity_mismatch',
    });
    delete plan.jobs[1].agentHarness;
    expect(() => comparisonReport(directory, plan)).toThrow('comparison_harness_identity_mismatch');
  });

  it('authenticates a historical module plan for a retired CLI harness', () => {
    const { directory, plan } = archivedHarness('cli', true);
    const report = comparisonReport(directory, plan);
    expectNativeComparison(directory, report);
    expect(report.comparisonKind).toBe('module-plan');
    expect(report.agentHarness?.id).toBe('cli');
  });
});
