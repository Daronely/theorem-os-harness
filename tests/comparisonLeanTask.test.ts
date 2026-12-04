import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { afterEach, describe, expect, it } from 'vitest';
import { comparisonReport } from '../scripts/mathematics/compareMathRuns';
import { getLeanTaskEnvironment } from '../src/math/leanTaskEnvironment';
import { mathDigest } from '../src/math/mathRuntimeIo';
import { comparisonPlan, historicalSkillBaseline, type HistoricalPlan } from './helpers/comparisonPlan';
import { expectNativeComparison } from './helpers/historicalReportNative';

const roots: string[] = [];
const source = 'namespace Diagnostic\ntheorem main (n : Nat) : n + 0 = n := by\n  sorry\nend Diagnostic\n';
afterEach(() => {
  for (const root of roots.splice(0)) fs.rmSync(root, { recursive: true, force: true });
});

function archivedLeanTask() {
  const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'comparison-lean-task-test-'));
  roots.push(directory);
  const environment = getLeanTaskEnvironment('standard');
  const sourceSha256 = mathDigest(source);
  const plan: HistoricalPlan = {
    ...historicalSkillBaseline(comparisonPlan(directory), 'native'),
    dataset: 'lean-task',
    sourceCommit: sourceSha256,
    sourceCommitKind: 'input-sha256',
    leanTask: {
      sourceRelativePath: 'source.lean',
      sourceSha256,
      environment: 'standard',
      toolchain: environment.toolchain,
      environmentDigest: environment.dependencyDigest,
    },
  };
  fs.writeFileSync(path.join(directory, 'source.lean'), source);
  fs.writeFileSync(path.join(directory, 'comparison.json'), JSON.stringify(plan));
  return { directory, plan };
}

describe('historical Lean task comparisons', () => {
  it('retains every planned missing attempt and unavailable usage in the report', () => {
    const { directory, plan } = archivedLeanTask(),
      report = comparisonReport(directory, plan);
    expectNativeComparison(directory, report);
    expect(report).toMatchObject({
      dataset: 'lean-task',
      sourceCommitKind: 'input-sha256',
      comparisonKind: 'system-mode',
    });
    expect(report.runs).toHaveLength(3);
    expect(report.runs.every(row => !row.accepted && row.status === 'missing' && row.totalTokens === null)).toBe(true);
    expect(report.totals.every(row => row.planned === 1 && row.accepted === 0 && row.missingTokenRuns === 1)).toBe(
      true,
    );
  });

  it('rejects a modified frozen snapshot', () => {
    const { directory, plan } = archivedLeanTask();
    fs.appendFileSync(path.join(directory, 'source.lean'), '-- edited snapshot\n');
    expect(() => comparisonReport(directory, plan)).toThrow('comparison_lean_task_source_changed');
  });

  it('rejects dataset metadata that misrepresents a Lean input as a source commit or different environment', () => {
    const { directory, plan } = archivedLeanTask();
    const missingKind = { ...plan, sourceCommitKind: undefined };
    expect(() => comparisonReport(directory, missingKind)).toThrow('comparison_lean_task_source_identity_mismatch');
    const environmentChanged = {
      ...plan,
      leanTask: { ...plan.leanTask!, environmentDigest: mathDigest('other-environment') },
    };
    expect(() => comparisonReport(directory, environmentChanged)).toThrow(
      'comparison_lean_task_source_identity_mismatch',
    );
    const wrongDataset = { ...plan, dataset: 'putnambench' as const };
    expect(() => comparisonReport(directory, wrongDataset)).toThrow('comparison_putnam_source_identity_mismatch');
    const unlabelled = { ...plan, dataset: undefined };
    expect(() => comparisonReport(directory, unlabelled)).toThrow('comparison_dataset_invalid');
  });
});
