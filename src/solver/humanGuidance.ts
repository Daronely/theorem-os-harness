import fs from 'node:fs';
import path from 'node:path';
import { z } from 'zod';
import { mathDigest, readMathText } from '../math/mathRuntimeIo';
import { isAllowedMathProofSource } from '../math/mathProofSourcePolicy';
import { repositoryRelativePath } from '../math/paths';

const identity = z.string().regex(/^[a-zA-Z0-9_-]{1,64}$/u);
const taskRef = z.object({ id: identity, version: z.string().min(1).max(128) }).strict();
const hash = z.string().regex(/^[a-f0-9]{64}$/u);
const candidateSchema = z
  .object({
    source: z
      .string()
      .min(1)
      .max(128 * 1024)
      .refine(
        value =>
          !value.includes('\0') &&
          Buffer.byteLength(value) <= 128 * 1024 &&
          Buffer.from(value, 'utf8').toString('utf8') === value,
      ),
    file: z
      .string()
      .min(1)
      .max(512)
      .refine(
        value =>
          repositoryRelativePath(value) === value &&
          !/[\u0000-\u001f\u007f]/u.test(value) &&
          isAllowedMathProofSource(value),
      ),
    sourceDigest: hash,
    baseCommit: z.string().regex(/^(?:[a-f0-9]{40}|[a-f0-9]{64})$/u),
    baseSourceDigest: hash,
    environmentDigest: hash,
    taskRef,
  })
  .strict()
  .refine(
    value => mathDigest(value.source) === value.sourceDigest,
    'Candidate source digest does not match its UTF-8 bytes.',
  );
const scopeSchema = z
  .object({ taskRef: taskRef.optional(), planVersion: z.string().min(1).max(128).optional() })
  .strict();
const evidenceRefSchema = z.discriminatedUnion('kind', [
  z.object({ kind: z.literal('edit'), id: identity }).strict(),
  z.object({ kind: z.literal('task'), ...taskRef.shape }).strict(),
  z.object({ kind: z.literal('plan'), version: z.string().min(1).max(128) }).strict(),
]);
const decisionRecordSchema = z
  .object({
    guidanceId: identity,
    status: z.enum(['accepted', 'declined', 'needs-info']),
    reason: z
      .string()
      .trim()
      .min(1)
      .max(2000)
      .refine(value => !value.includes('\0')),
    evidenceRefs: z.array(evidenceRefSchema).max(32).default([]),
    workerId: identity,
    decidedAt: z.string().datetime(),
    sourceTaskRef: taskRef.optional(),
    sourcePlanVersion: z.string().min(1).max(128).optional(),
  })
  .strict();
const recordSchema = z
  .object({
    id: identity,
    recipient: z.discriminatedUnion('kind', [
      z.object({ kind: z.literal('lead'), id: identity.optional() }).strict(),
      z.object({ kind: z.literal('task'), id: identity }).strict(),
      z.object({ kind: z.literal('worker'), id: identity }).strict(),
    ]),
    taskRef: taskRef.optional(),
    candidate: candidateSchema.optional(),
    text: z
      .string()
      .min(1)
      .max(8_000)
      .refine(value => Boolean(value.trim()) && !value.includes('\0') && Buffer.byteLength(value) <= 16_000),
    observationRef: z
      .object({ sequence: z.number().int().nonnegative(), stateDigest: z.string().regex(/^[a-f0-9]{64}$/u) })
      .strict(),
    status: z.enum(['queued', 'delivered', 'deferred', 'failed']),
    createdAt: z.string().datetime(),
    updatedAt: z.string().datetime(),
    deliveredTo: z.array(identity).optional(),
    reason: z.string().max(2_000).optional(),
    deliveredScope: scopeSchema.optional(),
    decision: decisionRecordSchema.optional(),
  })
  .strict();
type HumanGuidanceCandidate = {
  source: string;
  file: string;
  sourceDigest: string;
  baseCommit: string;
  baseSourceDigest: string;
  environmentDigest: string;
  taskRef: { id: string; version: string };
};
type HumanGuidanceScope = { taskRef?: { id: string; version: string }; planVersion?: string };
type HumanGuidanceDecisionInput = {
  guidanceId: string;
  status: 'accepted' | 'declined' | 'needs-info';
  reason: string;
  evidenceRefs: (
    { kind: 'edit'; id: string } | { kind: 'task'; id: string; version: string } | { kind: 'plan'; version: string }
  )[];
};
type HumanGuidanceDecision = HumanGuidanceDecisionInput & {
  workerId: string;
  decidedAt: string;
  sourceTaskRef?: { id: string; version: string };
  sourcePlanVersion?: string;
};
type HumanGuidanceInput = {
  id: string;
  recipient: { kind: 'lead'; id?: string } | { kind: 'task' | 'worker'; id: string };
  taskRef?: { id: string; version: string };
  text: string;
  candidate?: HumanGuidanceCandidate;
  observationRef: { sequence: number; stateDigest: string };
};
export type HumanGuidanceRecord = HumanGuidanceInput & {
  status: 'queued' | 'delivered' | 'deferred' | 'failed';
  createdAt: string;
  updatedAt: string;
  deliveredTo?: string[];
  reason?: string;
  deliveredScope?: HumanGuidanceScope;
  decision?: HumanGuidanceDecision;
};
const storeSchema = z
  .object({
    schema: z.literal('theorem-os.human-guidance.v1'),
    runId: z.string().min(1),
    records: z.array(recordSchema).max(512),
  })
  .strict();
const guidanceFile = (stateFile: string) => path.join(path.dirname(stateFile), 'human-guidance.json');
const maxBytes = 12 * 1024 * 1024;

/** Read historical guidance receipts for the workbench. */
export function readHumanGuidance(stateFile: string, runId: string): HumanGuidanceRecord[] {
  const file = guidanceFile(stateFile);
  if (!fs.existsSync(file)) return [];
  const parsed = storeSchema.safeParse(JSON.parse(readMathText(file, maxBytes)));
  if (!parsed.success || parsed.data.runId !== runId) throw new Error('math_guidance_store_invalid');
  if (new Set(parsed.data.records.map(record => record.id)).size !== parsed.data.records.length)
    throw new Error('math_guidance_store_invalid');
  return parsed.data.records as HumanGuidanceRecord[];
}
