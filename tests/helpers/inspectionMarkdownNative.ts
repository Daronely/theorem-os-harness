import { expect } from 'vitest';
import type { buildRunInspection, InspectionBase, renderRunInspection } from '../../src/solver/inspection';

export function checkedMarkdown(source: typeof renderRunInspection): typeof renderRunInspection {
  const addon = process.env.THEOREMOS_TEST_PROCESS_ADDON;
  if (!addon) return source;
  const handle = { exports: {} as { renderInspectionReport: typeof renderRunInspection } };
  process.dlopen(handle, addon);
  return report => {
    const expected = source(report);
    expect(handle.exports.renderInspectionReport(report)).toBe(expected);
    return expected;
  };
}

export function checkedInspection(source: typeof buildRunInspection): typeof buildRunInspection {
  const addon = process.env.THEOREMOS_TEST_PROCESS_ADDON;
  if (!addon) return source;
  const handle = { exports: {} as { buildInspectionBase(...args: Parameters<typeof source>): InspectionBase } };
  process.dlopen(handle, addon);
  return (state, result) => {
    const report = source(state, result);
    // Compare the report wire contract. The source object can contain undefined fields.
    expect(handle.exports.buildInspectionBase(state, result)).toEqual(JSON.parse(JSON.stringify(report)));
    return report;
  };
}

type Continuation = typeof import('../../src/solver/progress').buildProofContinuation;
type Snapshot = typeof import('../../src/solver/obligationProgress').captureObligationSnapshot;

function progressFromArchive(tasks: Parameters<Continuation>[0], options: Parameters<Snapshot>[1]) {
  const addon = process.env.THEOREMOS_TEST_PROCESS_ADDON;
  if (!addon) return;
  const handle = { exports: {} as { buildInspectionBase(state: unknown): InspectionBase } };
  process.dlopen(handle, addon);
  return handle.exports.buildInspectionBase({
    runId: 'stored-progress',
    phase: 'running',
    problem: {},
    turns: 0,
    environmentDigest: options?.environmentDigest,
    cooperation: { tasks, ...options },
  });
}
export function checkedContinuation(source: Continuation): Continuation {
  return (tasks, options) => {
    const expected = source(tasks, options),
      native = progressFromArchive(tasks, options);
    if (native) expect(native.continuation).toEqual(JSON.parse(JSON.stringify(expected)));
    return expected;
  };
}
export function checkedSnapshot(source: Snapshot): Snapshot {
  return (tasks, options) => {
    const expected = source(tasks, options),
      native = progressFromArchive(tasks, options);
    if (native) expect(native.mathematics.snapshot).toEqual(JSON.parse(JSON.stringify(expected)));
    return expected;
  };
}
