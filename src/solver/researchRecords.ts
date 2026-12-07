import { z } from 'zod';

type ResearchIdentity = Readonly<{
  problemReceiptDigest: string;
  environmentDigest: string;
  retrievalDigest?: string;
  knowledgeDigest?: string;
}>;
type Reference = Readonly<{ taskId: string; taskDigest: string }>;
type Dependency = Readonly<{
  taskId: string;
  taskDigest: string | null;
  findingDigest?: string;
  proof?: Readonly<{
    state: 'integrated' | 'checked' | 'conditional';
    taskDigest: string;
    conditions: readonly Reference[];
  }>;
  deliveries: readonly string[];
}>;
export type ResearchBasis = ResearchIdentity &
  Readonly<{
    schema: 'theorem-os.research-basis.v1';
    taskId: string;
    taskDigest: string;
    sourceDigest: string;
    dependencies: readonly Dependency[];
  }>;
export type ResearchRecord = Readonly<{
  schema: 'theorem-os.research-record.v1';
  id: string;
  taskId: string;
  taskDigest: string;
  assignmentKey: string;
  seedCommit: string;
  commit: string;
  basis: ResearchBasis;
  findingDigest: string;
  complete: boolean;
}>;

const identity = z.string().min(1),
  digest = z.string().regex(/^[a-f0-9]{64}$/u);
const referenceSchema = z
  .object({ taskId: identity, taskDigest: identity })
  .strict()
  .transform((value): Reference => ({ taskId: value.taskId, taskDigest: value.taskDigest }));
const proofSchema = z
  .object({
    state: z.enum(['integrated', 'checked', 'conditional']),
    taskDigest: identity,
    conditions: z.array(referenceSchema),
  })
  .strict()
  .transform((value): NonNullable<Dependency['proof']> => ({
    state: value.state,
    taskDigest: value.taskDigest,
    conditions: value.conditions,
  }));
const dependencySchema = z
  .object({
    taskId: identity,
    taskDigest: identity.nullable(),
    findingDigest: digest.optional(),
    proof: proofSchema.optional(),
    deliveries: z.array(digest),
  })
  .strict()
  .transform((value): Dependency => ({
    ...value,
    taskId: value.taskId,
    taskDigest: value.taskDigest,
    deliveries: value.deliveries,
  }));
export const researchBasisSchema = z
  .object({
    schema: z.literal('theorem-os.research-basis.v1'),
    taskId: identity,
    taskDigest: identity,
    sourceDigest: identity,
    problemReceiptDigest: identity,
    environmentDigest: identity,
    retrievalDigest: identity.optional(),
    knowledgeDigest: identity.optional(),
    dependencies: z.array(dependencySchema),
  })
  .strict()
  .transform((value): ResearchBasis => ({
    ...value,
    schema: value.schema,
    taskId: value.taskId,
    taskDigest: value.taskDigest,
    sourceDigest: value.sourceDigest,
    problemReceiptDigest: value.problemReceiptDigest,
    environmentDigest: value.environmentDigest,
    dependencies: value.dependencies,
  }));
export const researchRecordSchema = z
  .object({
    schema: z.literal('theorem-os.research-record.v1'),
    id: identity,
    taskId: identity,
    taskDigest: identity,
    assignmentKey: identity,
    seedCommit: identity,
    commit: identity,
    basis: researchBasisSchema,
    findingDigest: digest,
    complete: z.boolean(),
  })
  .strict()
  .refine(
    value => value.taskId === value.basis.taskId && value.taskDigest === value.basis.taskDigest,
    'Research completion must retain its captured task identity',
  )
  .transform((value): ResearchRecord => ({
    ...value,
    schema: value.schema,
    id: value.id,
    taskId: value.taskId,
    taskDigest: value.taskDigest,
    assignmentKey: value.assignmentKey,
    seedCommit: value.seedCommit,
    commit: value.commit,
    basis: value.basis,
    findingDigest: value.findingDigest,
    complete: value.complete,
  }));
