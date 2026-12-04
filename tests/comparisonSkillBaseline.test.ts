import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { comparisonReport } from '../scripts/mathematics/compareMathRuns';
import * as inspection from '../src/solver/inspection';
import * as deepseek from '../src/runtime/deepseek';
import * as sub2api from '../src/runtime/sub2api';
import { mathDigest } from '../src/math/mathRuntimeIo';
import type { SolverRunState } from '../src/solver/archive';
import { comparisonPlan, historicalSkillBaseline } from './helpers/comparisonPlan';
import { expectNativeComparison } from './helpers/historicalReportNative';

const roots: string[] = [];
afterEach(() => {
  vi.restoreAllMocks();
  for (const root of roots.splice(0)) fs.rmSync(root, { recursive: true, force: true });
});

function archivedSkillPlan(loading: 'native' | 'file' = 'native', common = false) {
  const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'comparison-skill-test-'));
  roots.push(directory);
  const plan = historicalSkillBaseline(comparisonPlan(directory, 2), loading);
  if (common) {
    Object.assign(plan, {
      commonResearchSkill: plan.skillBaseline,
      commonProviderProfile: { profile: '/frozen-existing-profile', digest: mathDigest('same-provider') },
    });
    for (const job of plan.jobs) Object.assign(job, { commonResearchSkill: plan.skillBaseline });
    vi.spyOn(deepseek, 'selectedDeepSeekProfile').mockReturnValue(undefined);
    vi.spyOn(sub2api, 'selectedSub2apiProfile').mockReturnValue({
      profile: '/frozen-existing-profile',
      digest: mathDigest('same-provider'),
    });
  }
  fs.writeFileSync(path.join(directory, 'comparison.json'), JSON.stringify(plan));
  return { directory, plan };
}

function observedStates(plan: Parameters<typeof comparisonReport>[1]) {
  const states = new Map(
    plan.jobs.map(job => [
      job.output,
      {
        schema: 'deepscientist.math.solver.v1',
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
        workerCount: job.arm === 'skill' ? 1 : plan.configuration.workers,
        coordination: job.arm === 'cooperative' ? 'cooperative' : 'independent',
        ...(job.researchSkill ? { researchMode: 'skill', researchSkill: job.researchSkill } : {}),
        ...(job.commonResearchSkill ? { commonResearchSkill: job.commonResearchSkill } : {}),
        ...(plan.commonProviderProfile
          ? {
              providerProfile: plan.commonProviderProfile.profile,
              providerProfileDigest: plan.commonProviderProfile.digest,
            }
          : {}),
      } as unknown as SolverRunState,
    ]),
  );
  vi.spyOn(inspection, 'readRunInspection').mockImplementation(output => ({
    stateFile: `${output}.runtime/state.json`,
    state: states.get(output)!,
    result: undefined,
    snapshot: undefined,
  }));
  return states;
}

describe('historical skill comparisons', () => {
  it.each(['native', 'file'] as const)('reads a frozen %s baseline', loading => {
    const { directory, plan } = archivedSkillPlan(loading);
    const report = comparisonReport(directory, plan);
    expect(report.runs).toHaveLength(6);
    expect(report.skillBaseline).toEqual(plan.skillBaseline);
    expectNativeComparison(directory, report);
  });

  it('does not count a legacy or changed skill result under the frozen skill treatment', () => {
    const { directory, plan } = archivedSkillPlan(),
      states = observedStates(plan),
      skillJob = plan.jobs[0];
    expect(comparisonReport(directory, plan).runs[0].comparisonIdentityMatches).toBe(true);
    const state = states.get(skillJob.output)!;
    state.researchSkill = { ...state.researchSkill!, digest: mathDigest('changed-skill') };
    expect(comparisonReport(directory, plan).runs[0]).toMatchObject({
      accepted: false,
      comparisonIdentityMatches: false,
      error: 'comparison_skill_identity_mismatch',
    });
    state.researchSkill = skillJob.researchSkill;
    delete state.researchMode;
    expect(comparisonReport(directory, plan).runs[0]).toMatchObject({
      accepted: false,
      error: 'comparison_skill_identity_mismatch',
    });
    state.researchMode = 'skill';
    state.workerCount = 4;
    expect(comparisonReport(directory, plan).runs[0]).toMatchObject({
      accepted: false,
      error: 'comparison_run_identity_mismatch',
    });
  });

  it('rejects an edited plan that silently omits the skill treatment identity', () => {
    const { directory, plan } = archivedSkillPlan();
    delete plan.jobs[0].researchSkill;
    expect(() => comparisonReport(directory, plan)).toThrow('comparison_skill_plan_identity_mismatch');
  });
  it('keeps missing usage and mismatched guidance, provider and budget attempts in the denominator', () => {
    const { directory, plan } = archivedSkillPlan('file', true),
      states = observedStates(plan);
    const first = states.get(plan.jobs[0].output)!;
    first.turns = 1;
    first.usage = undefined;
    first.usageAccounting = { startedTurns: 1, reportedTurns: 0, pending: false, incomplete: true };
    let report = comparisonReport(directory, plan);
    expect(report.runs[0]).toMatchObject({ totalTokens: null, usageComplete: false, accepted: false });
    const independent = states.get(plan.jobs[1].output)!;
    independent.commonResearchSkill = undefined;
    const cooperative = states.get(plan.jobs[2].output)!;
    cooperative.providerProfileDigest = mathDigest('different-provider');
    states.get(plan.jobs[3].output)!.tokenBudget!.maxTotalTokens = 20000;
    report = comparisonReport(directory, plan);
    expect(report.runs[1].error).toBe('comparison_common_guidance_identity_mismatch');
    expect(report.runs[2].error).toBe('comparison_common_provider_identity_mismatch');
    expect(report.runs[3].error).toBe('comparison_token_budget_mismatch');
    expect(report.runs).toHaveLength(6);
    expect(report.totals.reduce((total, row) => total + row.planned, 0)).toBe(6);
    expect(report.totals.reduce((total, row) => total + row.accepted, 0)).toBe(0);
  });
});
