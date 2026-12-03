import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { expect, it } from 'vitest';

it('keeps the historical TypeScript component entry from starting a fresh scheduling run', () => {
  const entry = path.resolve('scripts/mathematics/runGoalsFirst.ts');
  const result = spawnSync('bun', [entry, '--workers', '4', '--startup-only'], {
    encoding: 'utf8',
    timeout: 20_000,
    maxBuffer: 8_000,
  });
  expect(result.status, result.stderr).toBe(1);
  expect(result.stderr).toContain('math_legacy_collaboration_retired');
});
