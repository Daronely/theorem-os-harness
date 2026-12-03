import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { execFileSync } from 'node:child_process';
import { buildTheoremKnowledge } from '../../src/solver/theoremKnowledge';
import {
  importKnowledgeRuns as legacy,
  importTeamKnowledgeDeliveries as legacyTeam,
} from '../../src/solver/theoremKnowledgeRuns';

// Reuse the original fixtures, including historical receipts, moved repositories and segmented declarations.
export function importKnowledgeRuns(...args: Parameters<typeof legacy>) {
  const result = legacy(...args);
  compareKnowledgeImport(result, [
    ...args[0].flatMap(file => ['--state', file]),
    ...(args[1]?.includeFindings ? ['--include-findings'] : []),
  ]);
  return result;
}
export function importTeamKnowledgeDeliveries(...args: Parameters<typeof legacyTeam>) {
  const result = legacyTeam(...args);
  compareKnowledgeImport(result, ['--state', args[0], ...args[1].flatMap(id => ['--team-delivery', id])]);
  return result;
}
export function compareKnowledgeImport(result: ReturnType<typeof legacy>, inputs: string[]) {
  const binary = process.env.THEOREMOS_TEST_BINARY;
  if (!binary) return;
  const dir = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'native-run-import-')));
  try {
    const output = path.join(dir, 'base.json'),
      report = path.join(dir, 'report.json');
    execFileSync(binary, ['knowledge', 'build', ...inputs, '--format', 'v1', '--output', output, '--report', report], {
      env: { ...process.env, THEOREMOS_LIBRARY_HOST_CONFIG: undefined },
    });
    assert.deepEqual(
      JSON.parse(fs.readFileSync(output, 'utf8')),
      JSON.parse(JSON.stringify(buildTheoremKnowledge(result.candidates, undefined, result.findings))),
    );
    assert.deepEqual(JSON.parse(fs.readFileSync(report, 'utf8')).skipped, result.skipped);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
}
