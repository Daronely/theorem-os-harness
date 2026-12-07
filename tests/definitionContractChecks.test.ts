import { expect, it } from 'vitest';
import { nextCheckRecordSchema } from '../src/solver/nextCheckContract';
import { taskVersion } from '../src/solver/tasks';
import saved from './fixtures/definition-contract-check.json';

it('reads an archived definition check and retains its advisory task identity', () => {
  const record = nextCheckRecordSchema.parse(saved.record);
  expect(record).toEqual(saved.record);
  expect(record.taskDigest).toBe(
    taskVersion({ ...saved.node.task, kind: 'research', reviewScope: 'feasibility', sharing: 'group' }),
  );
  expect(record.id).toBe(saved.node.nextCheckId);
  expect(record.status).toBe('pending');
});
