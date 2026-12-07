import type { NextCheck } from './mathematicalGapContract';
import { nextCheckSchema } from './mathematicalGapContract';
import { z } from 'zod';

const GOAL_PROGRESS_REASON_MAX_LENGTH = 2000;
type GoalProgressNextCheck = NextCheck & { targetTaskId: string; taskDigest?: string };
export type GoalProgressState = {
  schema: 'theoremos.goal-progress.v1';
  problemReceiptDigest: string;
  sequence: number;
  goals: {
    key: string;
    proofPath: string;
    theoremName: string;
    taskId?: string;
    activeMs: number;
    observedAt: number;
    active: boolean;
    seenEvidence: string[];
    lastProgressAt?: number;
    closed: boolean;
    /** Active effort since an already observed frontier obligation closed unconditionally. */
    coreActiveMs?: number;
    coreSeenEvidence?: string[];
    lastCoreProgressAt?: number;
    lastReviewedCoreMs?: number;
    coreFrontier?: { taskId: string; taskDigest: string; contractDigest: string }[];
  }[];
  pending?: { id: string; at: number; goalKeys: string[]; goalIds: string[]; retryAt?: number };
  decisions?: { id: string; at: number; reason: string; goalKeys: string[]; nextChecks?: GoalProgressNextCheck[] }[];
};
const savedCount = z.number().int().nonnegative().max(Number.MAX_SAFE_INTEGER);
/** Optional additions preserve checkpoints written before core tracking and executable reviews. */
export const goalProgressStateSchema = z
  .object({
    schema: z.literal('theoremos.goal-progress.v1'),
    problemReceiptDigest: z.string(),
    sequence: savedCount,
    goals: z.array(
      z.object({
        key: z.string(),
        proofPath: z.string(),
        theoremName: z.string(),
        taskId: z.string().optional(),
        activeMs: savedCount,
        observedAt: savedCount,
        active: z.boolean(),
        seenEvidence: z.array(z.string()),
        lastProgressAt: savedCount.optional(),
        closed: z.boolean(),
        coreActiveMs: savedCount.optional(),
        coreSeenEvidence: z.array(z.string()).optional(),
        lastCoreProgressAt: savedCount.optional(),
        lastReviewedCoreMs: savedCount.optional(),
        coreFrontier: z
          .array(z.object({ taskId: z.string(), taskDigest: z.string(), contractDigest: z.string() }))
          .optional(),
      }),
    ),
    pending: z
      .object({
        id: z.string(),
        at: savedCount,
        goalKeys: z.array(z.string()),
        goalIds: z.array(z.string()),
        retryAt: savedCount.optional(),
      })
      .optional(),
    decisions: z
      .array(
        z.object({
          id: z.string(),
          at: savedCount,
          reason: z.string().min(1).max(GOAL_PROGRESS_REASON_MAX_LENGTH),
          goalKeys: z.array(z.string()),
          nextChecks: z
            .array(nextCheckSchema.required({ targetTaskId: true }).extend({ taskDigest: z.string().optional() }))
            .min(1)
            .max(32)
            .optional(),
        }),
      )
      .max(16)
      .optional(),
  })
  .transform((value): GoalProgressState => value as GoalProgressState);
