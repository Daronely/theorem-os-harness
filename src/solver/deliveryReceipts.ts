import { z } from 'zod';

export const deliveryReceiptSchema = z.object({
  id: z.string(),
  submissionDigest: z.string(),
  workerId: z.string(),
  assignmentKey: z.string(),
  taskId: z.string(),
  taskDigest: z.string(),
  seedCommit: z.string(),
  environmentDigest: z.string(),
  createdAt: z.number().int().nonnegative(),
  status: z.enum(['needs-correction', 'recorded', 'superseded']),
  code: z.string(),
  issues: z.array(z.object({ path: z.string(), message: z.string() })),
  /** Verified link to an earlier rejected submission in this exact assignment. */
  replacesReceipt: z.string().optional(),
});
export type DeliveryReceipt = z.infer<typeof deliveryReceiptSchema>;
