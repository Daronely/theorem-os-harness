import { z } from 'zod';

/** Search state is advisory process history, never a proof receipt or acceptance cache. */
const digest = z.string().regex(/^[a-f0-9]{64}$/u);
const identity = z.string().min(1).max(256);
const counter = z.number().int().min(0).max(Number.MAX_SAFE_INTEGER);
const toolUsageSchema = z
  .object({ issued: counter, completed: counter, replay: counter, durationMs: counter })
  .strict();
export const proofSearchCheckpointReferenceSchema = z
  .object({
    path: z
      .string()
      .min(1)
      .max(4096)
      .refine(value => !value.includes('\0')),
    digest,
  })
  .strict();
export type ProofSearchCheckpointReference = z.infer<typeof proofSearchCheckpointReferenceSchema>;

export const proofSearchRecordSchema = z
  .object({
    schema: z.literal('theorem-os.proof-search-record.v1'),
    taskId: identity,
    taskDigest: identity,
    problemReceiptDigest: identity,
    environmentDigest: identity,
    sourceDigest: digest,
    projectionDigest: digest,
    backendDigest: digest,
    basisDigest: digest,
    generation: z.number().int().min(0).max(Number.MAX_SAFE_INTEGER),
    history: digest.optional(),
    workerId: identity,
    assignmentKey: z.string().min(1).max(4096),
    createdAt: z.number().int().min(0).max(Number.MAX_SAFE_INTEGER),
    checkpoint: proofSearchCheckpointReferenceSchema,
    /** Worker-reported tool counters only; these never replace host model usage or proof receipts. */
    toolUsage: toolUsageSchema.optional(),
    evidence: z.literal('advisory-proof-search'),
    proofAcceptance: z.literal('not-accepted'),
  })
  .strict();
export type ProofSearchRecord = z.infer<typeof proofSearchRecordSchema>;
