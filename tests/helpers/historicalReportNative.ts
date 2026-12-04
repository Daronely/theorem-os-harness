import fs from 'node:fs';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { expect } from 'vitest';
import { canonicalMathJson, mathDigest } from '../../src/math/mathRuntimeIo';

export function nativeReport(command: 'compare' | 'sample-putnam', phase: string, directory: string) {
  const run = spawnSync(process.env.THEOREMOS_TEST_BINARY!, [command, '--phase', phase, '--directory', directory], {
    encoding: 'utf8',
    env: { ...process.env, PATH: '' },
  });
  if (run.status !== 0) throw new Error(run.stderr);
  return JSON.parse(run.stdout);
}

/** Regenerate the same frozen experiment with the installed binary and authenticate its saved report. */
export function expectNativeComparison(directory: string, reference: { generatedAt: number; reportHash: string }) {
  if (!process.env.THEOREMOS_TEST_BINARY) return;
  nativeReport('compare', 'report', directory);
  const { generatedAt, reportHash, ...body } = JSON.parse(fs.readFileSync(path.join(directory, 'report.json'), 'utf8'));
  const { generatedAt: _time, reportHash: _hash, ...expected } = reference;
  expect(body).toEqual(JSON.parse(JSON.stringify(expected)));
  expect(reportHash).toBe(mathDigest(canonicalMathJson({ ...body, generatedAt })));
}
