import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  compareMathRuns,
  comparisonOrder,
  comparisonReport,
  comparisonTotals,
} from '../scripts/mathematics/compareMathRuns';
import { configuredSolverModules, directSolverModules, solverMethodDigest } from '../src/solver/modules';
import { canonicalMathJson, mathDigest } from '../src/math/mathRuntimeIo';
import { readSolverRunState } from '../src/solver/archive';

const directories: string[] = [];
afterEach(() => {
  vi.restoreAllMocks();
  for (const directory of directories.splice(0)) fs.rmSync(directory, { recursive: true, force: true });
});
const temporary = (prefix: string) => {
  const directory = fs.mkdtempSync(path.join(os.tmpdir(), prefix));
  directories.push(directory);
  return directory;
};
const planIdentity = {
  schema: 'deepscientist.math.comparison.v1' as const,
  problem: 'p',
  sourceCommit: 'source',
  taskDigest: 'task',
  buildDigest: 'build',
  environmentDigest: 'environment',
};

describe('configured research comparisons', () => {
  it('preserves historical default module hashes and distinguishes the new configurations', () => {
    const previous = mathDigest(
      canonicalMathJson({
        id: directSolverModules.id,
        versions: Object.entries(directSolverModules)
          .filter(([key]) => key !== 'id')
          .map(([key, module]) => [key, (module as { version: string }).version]),
      }),
    );
    expect(solverMethodDigest(directSolverModules, 'cooperative')).toBe(previous);
    expect(solverMethodDigest(directSolverModules, 'independent')).not.toBe(previous);
    expect(solverMethodDigest(configuredSolverModules('direct', 'continuation'), 'cooperative')).not.toBe(previous);
  });

  it('rotates arm order and includes missing runs in the planned denominator', () => {
    expect(comparisonOrder(3).map(row => row.arm)).toEqual([
      'single',
      'independent',
      'cooperative',
      'independent',
      'cooperative',
      'single',
      'cooperative',
      'single',
      'independent',
    ]);
    const totals = comparisonTotals([
      { arm: 'single', accepted: true, totalTokens: 100 },
      { arm: 'single', accepted: false, totalTokens: null },
      { arm: 'independent', accepted: false, totalTokens: 200 },
    ]);
    expect(totals[0]).toMatchObject({
      planned: 2,
      accepted: 1,
      acceptanceRate: 0.5,
      missingTokenRuns: 1,
      reportedTokens: 100,
    });
    expect(totals[2]).toMatchObject({ planned: 0, acceptanceRate: null });
  });

  it('rejects changing the frozen evaluator allowance after preparation', async () => {
    await expect(
      compareMathRuns(['--phase', 'report', '--directory', '/unused-comparison', '--evaluator-timeout-seconds', '0']),
    ).rejects.toThrow('evaluator-timeout-seconds is frozen during prepare');
  });

  it.each(['provider-observed-dispatch-limit', 'provider-observed-upstream-request-limit'] as const)(
    'preserves %s overrun and rejects a changed or absent finite allowance',
    enforcement => {
      const directory = temporary('math-comparison-budget-');
      const output = path.join(directory, 'result.json');
      const plan = {
        ...planIdentity,
        configuration: {
          model: 'fixture',
          effort: 'xhigh',
          method: 'direct',
          scheduler: 'continuation',
          workers: 2,
          maxTurns: 0,
          maxRunSeconds: 0,
          maxTurnSeconds: 0,
          maxTotalTokens: 100,
        },
        jobs: [
          {
            arm: 'single' as const,
            repetition: 1,
            launch: '',
            launchDigest: '',
            output,
            receiptDigest: 'receipt',
            methodDigest: 'method',
          },
        ],
      };
      fs.mkdirSync(output + '.runtime');
      const stateFile = output + '.runtime/state.json';
      const tokenBudget = {
        maxTotalTokens: 100,
        enforcement,
        status: 'exhausted',
        reportedTotalTokens: 120,
        usageComplete: true,
        overrunTokens: 20,
        reason: 'math_total_token_limit',
      };
      const requestUsageAccounting =
        enforcement === 'provider-observed-upstream-request-limit'
          ? { startedRequests: 3, reportedRequests: 3, pendingRequests: 0, incomplete: false }
          : undefined;
      const state = {
        schema: 'deepscientist.math.solver.v1',
        runId: 'run',
        problem: { workspace: directory, receiptDigest: 'receipt' },
        taskDigest: 'task',
        buildDigest: 'build',
        environmentDigest: 'environment',
        evaluatorDigest: mathDigest('host-default'),
        methodDigest: 'method',
        model: 'fixture',
        effort: 'xhigh',
        worktree: directory,
        phase: 'finished',
        turns: 1,
        coordination: 'independent',
        workerCount: 1,
        usage: { totalTokens: 120 },
        usageAccounting: {
          startedTurns: 1,
          reportedTurns: requestUsageAccounting ? 0 : 1,
          pending: false,
          incomplete: Boolean(requestUsageAccounting),
        },
        requestUsageAccounting,
        tokenBudget,
      };
      fs.writeFileSync(stateFile, JSON.stringify(state));
      fs.writeFileSync(
        output,
        JSON.stringify({
          schema: 'deepscientist.math.run.v2',
          runId: 'run',
          stateFile,
          status: 'limit_reached',
          reason: 'math_total_token_limit',
        }),
      );
      const before = fs.readFileSync(stateFile),
        report = comparisonReport(directory, plan);
      expect(readSolverRunState(stateFile).requestUsageAccounting).toEqual(requestUsageAccounting);
      expect(report.tokenBudgetEnforcement).toBe(enforcement);
      expect(report.runs[0]).toMatchObject({
        status: 'limit_reached',
        accepted: false,
        totalTokens: 120,
        usageComplete: true,
        overrunTokens: 20,
        tokenBudget,
        knowledgeFunnel: null,
      });
      expect(fs.readFileSync(stateFile)).toEqual(before);
      fs.writeFileSync(stateFile, JSON.stringify({ ...state, tokenBudget: { ...tokenBudget, maxTotalTokens: 200 } }));
      expect(comparisonReport(directory, plan).runs[0]).toMatchObject({
        status: 'invalid',
        accepted: false,
        totalTokens: null,
        usageComplete: false,
        error: 'comparison_token_budget_mismatch',
      });
      fs.writeFileSync(stateFile, JSON.stringify({ ...state, tokenBudget: undefined }));
      expect(comparisonReport(directory, plan).runs[0]).toMatchObject({
        status: 'invalid',
        accepted: false,
        error: 'comparison_token_budget_mismatch',
      });
    },
  );

  it.each([
    {
      name: 'dispatch and upstream-request records',
      enforcements: ['provider-observed-dispatch-limit', 'provider-observed-upstream-request-limit'],
      expected: 'mixed',
    },
    {
      name: 'upstream-request and untracked legacy records',
      enforcements: ['provider-observed-upstream-request-limit', undefined],
      expected: 'mixed',
    },
    { name: 'untracked legacy records', enforcements: [undefined, undefined], expected: 'unknown' },
  ])('reports $name without overstating enforcement', ({ enforcements, expected }) => {
    const directory = temporary('math-comparison-enforcement-');
    const plan = {
      ...planIdentity,
      configuration: {
        model: 'fixture',
        effort: 'xhigh',
        method: 'direct',
        scheduler: 'plan',
        workers: 2,
        maxTurns: 20,
        maxRunSeconds: 1800,
        maxTurnSeconds: 180,
        maxTotalTokens: 0,
      },
      jobs: enforcements.map((enforcement, index) => {
        const output = path.join(directory, `result-${index}.json`),
          stateFile = `${output}.runtime/state.json`;
        fs.mkdirSync(path.dirname(stateFile));
        fs.writeFileSync(
          stateFile,
          JSON.stringify({
            schema: 'deepscientist.math.solver.v1',
            runId: `run-${index}`,
            problem: { workspace: directory, receiptDigest: 'receipt' },
            taskDigest: 'task',
            buildDigest: 'build',
            environmentDigest: 'environment',
            evaluatorDigest: mathDigest('host-default'),
            methodDigest: 'method',
            model: 'fixture',
            effort: 'xhigh',
            worktree: directory,
            phase: 'finished',
            turns: 1,
            coordination: 'independent',
            workerCount: 1,
            usage: { totalTokens: 40 },
            usageAccounting: { startedTurns: 1, reportedTurns: 1, pending: false, incomplete: false },
            tokenBudget: enforcement
              ? {
                  maxTotalTokens: 0,
                  enforcement,
                  status: 'unlimited',
                  reportedTotalTokens: 40,
                  usageComplete: true,
                  overrunTokens: 0,
                }
              : undefined,
          }),
        );
        fs.writeFileSync(
          output,
          JSON.stringify({
            schema: 'deepscientist.math.run.v2',
            runId: `run-${index}`,
            stateFile,
            status: 'incomplete',
          }),
        );
        return {
          arm: 'single',
          repetition: index + 1,
          launch: '',
          launchDigest: '',
          output,
          receiptDigest: 'receipt',
          methodDigest: 'method',
        };
      }),
    };
    const report = comparisonReport(directory, plan);
    expect(report.tokenBudgetEnforcement).toBe(expected);
    expect(report.runs.map(row => row.tokenBudget?.enforcement)).toEqual(enforcements);
    expect(report.runs.map(row => row.status)).toEqual(['incomplete', 'incomplete']);
    expect(report.runs.every(row => row.usageComplete && row.totalTokens === 40 && !row.accepted)).toBe(true);
  });

  it.each([
    {
      name: 'a peer blocked before its first upstream request',
      consumed: 100,
      peerAttempted: false,
      inheritedIncomplete: false,
      totalTokens: 100,
      budgetStatus: 'exhausted',
    },
    {
      name: 'all roles blocked before any upstream request',
      consumed: 0,
      peerAttempted: false,
      inheritedIncomplete: false,
      totalTokens: 0,
      budgetStatus: 'available',
    },
    {
      name: 'a peer with inherited incomplete usage',
      consumed: 40,
      peerAttempted: false,
      inheritedIncomplete: true,
      totalTokens: null,
      budgetStatus: 'usage-unavailable',
    },
    {
      name: 'a peer with an attempted request missing its receipt',
      consumed: 40,
      peerAttempted: true,
      inheritedIncomplete: false,
      totalTokens: null,
      budgetStatus: 'usage-unavailable',
    },
  ])(
    'accounts for $name using actual upstream attempts',
    ({ consumed, peerAttempted, inheritedIncomplete, totalTokens, budgetStatus }) => {
      const directory = temporary('math-comparison-zero-requests-');
      const output = path.join(directory, 'result.json'),
        stateFile = `${output}.runtime/state.json`;
      const plan = {
        ...planIdentity,
        configuration: {
          model: 'fixture',
          effort: 'high',
          method: 'direct',
          scheduler: 'plan',
          workers: 2,
          maxTurns: 20,
          maxRunSeconds: 600,
          maxTurnSeconds: 180,
          maxTotalTokens: 100,
        },
        jobs: [
          {
            arm: 'independent',
            repetition: 1,
            launch: '',
            launchDigest: '',
            output,
            receiptDigest: 'receipt',
            methodDigest: 'method',
          },
        ],
      };
      const turns = { startedTurns: 1, reportedTurns: 0, pending: false, incomplete: true };
      fs.mkdirSync(path.dirname(stateFile));
      fs.writeFileSync(
        stateFile,
        JSON.stringify({
          schema: 'deepscientist.math.solver.v1',
          runId: 'run',
          problem: { workspace: directory, receiptDigest: 'receipt' },
          taskDigest: 'task',
          buildDigest: 'build',
          environmentDigest: 'environment',
          evaluatorDigest: mathDigest('host-default'),
          methodDigest: 'method',
          model: 'fixture',
          effort: 'high',
          worktree: directory,
          phase: 'finished',
          turns: 2,
          coordination: 'independent',
          workerCount: 2,
          usage: consumed ? { totalTokens: consumed } : undefined,
          workers: [
            {
              id: 'solver',
              role: 'lead',
              worktree: directory,
              phase: 'finished',
              turns: 1,
              usageAccounting: turns,
              usage: consumed ? { totalTokens: consumed } : undefined,
              requestUsageAccounting: {
                startedRequests: consumed ? 1 : 0,
                reportedRequests: consumed ? 1 : 0,
                pendingRequests: 0,
                incomplete: false,
              },
            },
            {
              id: 'researcher-1',
              role: 'researcher',
              worktree: directory,
              phase: 'finished',
              turns: 1,
              error: 'math_total_token_limit',
              usageAccounting: turns,
              requestUsageAccounting: {
                startedRequests: Number(peerAttempted),
                reportedRequests: 0,
                pendingRequests: 0,
                incomplete: inheritedIncomplete,
              },
            },
          ],
          tokenBudget: {
            maxTotalTokens: 100,
            enforcement: 'provider-observed-upstream-request-limit',
            status: 'available',
            reportedTotalTokens: consumed,
            usageComplete: true,
            overrunTokens: 0,
          },
        }),
      );
      fs.writeFileSync(
        output,
        JSON.stringify({ schema: 'deepscientist.math.run.v2', runId: 'run', stateFile, status: 'incomplete' }),
      );
      const report = comparisonReport(directory, plan);
      expect(report.runs[0]).toMatchObject({
        status: 'incomplete',
        accepted: false,
        totalTokens,
        usageComplete: totalTokens !== null,
        missingUsageWorkers: totalTokens === null ? ['researcher-1'] : [],
        tokenBudget: {
          enforcement: 'provider-observed-upstream-request-limit',
          status: budgetStatus,
          reportedTotalTokens: consumed,
          usageComplete: totalTokens !== null,
        },
      });
      expect(report.totals[1]).toMatchObject({
        planned: 1,
        reportedTokens: totalTokens ?? 0,
        missingTokenRuns: totalTokens === null ? 1 : 0,
      });
    },
  );

  it('keeps partial provider consumption visible without treating missing role usage as complete', () => {
    const directory = temporary('math-comparison-partial-budget-');
    const output = path.join(directory, 'result.json');
    const plan = {
      ...planIdentity,
      configuration: {
        model: 'fixture',
        effort: 'xhigh',
        method: 'direct',
        scheduler: 'continuation',
        workers: 2,
        maxTurns: 0,
        maxRunSeconds: 0,
        maxTurnSeconds: 0,
        maxTotalTokens: 100,
      },
      jobs: [
        {
          arm: 'independent' as const,
          repetition: 1,
          launch: '',
          launchDigest: '',
          output,
          receiptDigest: 'receipt',
          methodDigest: 'method',
        },
      ],
    };
    fs.mkdirSync(output + '.runtime');
    const stateFile = output + '.runtime/state.json';
    fs.writeFileSync(
      stateFile,
      JSON.stringify({
        schema: 'deepscientist.math.solver.v1',
        runId: 'run',
        problem: { workspace: directory, receiptDigest: 'receipt' },
        taskDigest: 'task',
        buildDigest: 'build',
        environmentDigest: 'environment',
        evaluatorDigest: mathDigest('host-default'),
        methodDigest: 'method',
        model: 'fixture',
        effort: 'xhigh',
        worktree: directory,
        phase: 'finished',
        turns: 2,
        coordination: 'independent',
        workerCount: 2,
        usage: { totalTokens: 50 },
        workers: [
          {
            id: 'solver',
            role: 'lead',
            worktree: directory,
            phase: 'finished',
            turns: 1,
            usage: { totalTokens: 50 },
            usageAccounting: { startedTurns: 1, reportedTurns: 1, pending: false, incomplete: false },
          },
          {
            id: 'researcher-1',
            role: 'researcher',
            worktree: directory,
            phase: 'finished',
            turns: 1,
            error: 'provider failed',
            usageAccounting: { startedTurns: 1, reportedTurns: 0, pending: false, incomplete: true },
          },
        ],
        tokenBudget: {
          maxTotalTokens: 100,
          enforcement: 'provider-observed-dispatch-limit',
          status: 'usage-unavailable',
          reportedTotalTokens: 50,
          usageComplete: false,
          overrunTokens: 0,
          reason: 'math_model_usage_unavailable',
        },
      }),
    );
    fs.writeFileSync(
      output,
      JSON.stringify({
        schema: 'deepscientist.math.run.v2',
        runId: 'run',
        stateFile,
        status: 'limit_reached',
        reason: 'math_model_usage_unavailable',
      }),
    );
    const report = comparisonReport(directory, plan);
    expect(report.runs[0]).toMatchObject({
      status: 'limit_reached',
      accepted: false,
      totalTokens: null,
      usageComplete: false,
      missingUsageWorkers: ['researcher-1'],
      tokenBudget: { reportedTotalTokens: 50, usageComplete: false },
      overrunTokens: 0,
    });
    expect(report.totals[1]).toMatchObject({ planned: 1, accepted: 0, missingTokenRuns: 1, reportedTokens: 0 });
  });

  it('reports failed usage, partial usage and missing results without manufacturing acceptance', () => {
    const directory = temporary('math-comparison-');
    const plan = {
      ...planIdentity,
      configuration: {
        model: 'fixture',
        effort: 'xhigh',
        method: 'direct',
        scheduler: 'plan',
        workers: 2,
        maxTurns: 20,
        maxRunSeconds: 1800,
        maxTurnSeconds: 180,
      },
      jobs: comparisonOrder(1).map(item => ({
        ...item,
        launch: path.join(directory, item.arm + '-launch.json'),
        launchDigest: 'launch',
        output: path.join(directory, item.arm + '.json'),
        receiptDigest: 'receipt',
        methodDigest: 'method',
      })),
    };
    for (const job of plan.jobs.slice(0, 2)) {
      const runtime = job.output + '.runtime';
      fs.mkdirSync(runtime);
      const stateFile = path.join(runtime, 'state.json');
      fs.writeFileSync(
        stateFile,
        JSON.stringify({
          schema: 'deepscientist.math.solver.v1',
          runId: job.arm,
          problem: { workspace: directory, receiptDigest: 'receipt' },
          taskDigest: 'task',
          buildDigest: 'build',
          environmentDigest: 'environment',
          evaluatorDigest: mathDigest('host-default'),
          methodDigest: 'method',
          model: 'fixture',
          effort: 'xhigh',
          worktree: directory,
          phase: 'finished',
          turns: 2,
          coordination: 'independent',
          workerCount: job.arm === 'single' ? 1 : 2,
          dispatchCounts: { proof: 2 },
          solveStartedAt: 1000,
          solveFinishedAt: 5500,
          usage: { totalTokens: 100 },
          workers:
            job.arm === 'single'
              ? undefined
              : [
                  {
                    id: 'solver',
                    role: 'lead',
                    worktree: directory,
                    phase: 'finished',
                    turns: 1,
                    usage: { totalTokens: 100 },
                  },
                  {
                    id: 'engineer',
                    role: 'engineer',
                    worktree: directory,
                    phase: 'finished',
                    turns: 1,
                    error: 'provider failed',
                  },
                ],
        }),
      );
      fs.writeFileSync(
        job.output,
        JSON.stringify({
          schema: 'deepscientist.math.run.v2',
          runId: job.arm,
          stateFile,
          status: 'runtime_error',
          reason: 'fixture failure',
        }),
      );
    }
    const report = comparisonReport(directory, plan);
    expect(report.runs.map(row => row.status)).toEqual(['runtime_error', 'runtime_error', 'missing']);
    expect(report.runs.map(row => row.totalTokens)).toEqual([100, null, null]);
    expect(report.runs.map(row => row.usageComplete)).toEqual([true, false, false]);
    expect(report.runs.every(row => row.tokenBudget === null)).toBe(true);
    expect(report.runs[0]).toMatchObject({ dispatches: 2, dispatchCounts: { proof: 2 }, solveWallMs: 4500 });
    expect(report.runs[1].missingUsageWorkers).toEqual(['engineer']);
    expect(report.runs.every(row => !row.accepted)).toBe(true);
    expect(report.totals.every(row => row.planned === 1)).toBe(true);
    const stateFile = plan.jobs[0].output + '.runtime/state.json';
    const state = JSON.parse(fs.readFileSync(stateFile, 'utf8'));
    const check = {
      commit: 'commit',
      sourceDigest: 'source',
      passed: true,
      verification: {
        status: 'kernel_verified',
        targetCommit: 'commit',
        results: [
          {
            status: 'kernel_verified',
            targetCommit: 'commit',
            proofPath: 'Submission.lean',
            theoremName: 'target',
            statementHash: 'informal',
            leanStatementHash: 'formal',
            claim: 'statement',
            sourceDeclarationHash: 'declaration',
          },
        ],
      },
    };
    fs.writeFileSync(
      stateFile,
      JSON.stringify({
        ...state,
        check,
        problem: {
          ...state.problem,
          targets: [{ proofPath: 'Submission.lean', theoremName: 'target', declarationHash: 'declaration' }],
          contract: { statementHash: 'informal', leanStatementHash: 'formal' },
        },
      }),
    );
    fs.writeFileSync(
      plan.jobs[0].output,
      JSON.stringify({
        schema: 'deepscientist.math.run.v2',
        runId: 'single',
        stateFile,
        status: 'evaluated_passed',
        completion_signal_valid: true,
        solver_ready_receipt_valid: true,
        solution_commit: 'commit',
        evaluator: { status: 'passed', method: 'host-lean-kernel-all-targets', official: false, verification: check },
      }),
    );
    expect(comparisonReport(directory, plan).runs[0].accepted).toBe(true);
    const result = JSON.parse(fs.readFileSync(plan.jobs[0].output, 'utf8'));
    result.evaluator.verification.verification.results[0].theoremName = 'wrong-target';
    fs.writeFileSync(plan.jobs[0].output, JSON.stringify(result));
    expect(comparisonReport(directory, plan).runs[0]).toMatchObject({
      accepted: false,
      error: 'comparison_acceptance_evidence_incomplete',
    });
    fs.writeFileSync(stateFile, JSON.stringify({ ...state, methodDigest: 'another method' }));
    expect(comparisonReport(directory, plan).runs[0]).toMatchObject({ status: 'invalid', accepted: false });
  });
});
