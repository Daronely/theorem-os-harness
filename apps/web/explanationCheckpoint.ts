import { z } from 'zod';
import { informalizationDigest } from '../../src/math/informalization';
import { mathDigest } from '../../src/math/mathRuntimeIo';
import type { WorkerExplanationInput } from './shared';

export const maxExplanationMessageBytes = 32 * 1024 * 1024;
const workspacePath = z
  .string()
  .regex(/^batches\/[0-9]+\/round-[0-9]+\/(?:retry-[a-f0-9-]{36}\/)?(?:write|audit-[A-Za-z0-9_-]{1,80}-[0-9]+)$/u);
const files = {
  'INPUT.json': 8_000_000,
  'ROLE.md': 1_000_000,
  'OUTPUT.schema.json': 1_000_000,
  'OUTPUT.json': 4_000_000,
} as const;
const roleSchema = z
  .object({
    'INPUT.json': z.string().max(files['INPUT.json']),
    'ROLE.md': z.string().max(files['ROLE.md']),
    'OUTPUT.schema.json': z.string().max(files['OUTPUT.schema.json']),
    'OUTPUT.json': z.string().max(files['OUTPUT.json']),
  })
  .strict();
export const explanationCheckpointSchema = z
  .object({
    schema: z.literal('theorem-os.web-explanation-checkpoint.v1'),
    state: z.string().max(64_000_000),
    outline: z.string().max(64_000_000),
    workspaces: z.record(workspacePath, roleSchema),
  })
  .strict();

/** The storage key also scopes the checkpoint to the owner, run, target and language. */
export function explanationCheckpointBinding(input: WorkerExplanationInput): string {
  const { id: _id, apiKey: _key, checkpoint: _checkpoint, proof, provider, ...request } = input;
  return informalizationDigest({
    ...request,
    proofDigest: mathDigest(proof),
    provider: { id: provider.id, baseUrl: provider.baseUrl, harness: provider.harness, execution: provider.execution },
  });
}
