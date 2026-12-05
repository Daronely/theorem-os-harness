import fs from 'node:fs';
import path from 'node:path';
import { z } from 'zod';
import { canonicalMathJson, mathDigest, readMathText } from '../math/mathRuntimeIo';
import { assertMathCanonicalPath, isMathPathWithin } from '../math/paths';
import { teamExposureKind, teamSpawnHistory } from './agentTeamState';
import type { DeclarationChange } from './cooperativeProof';
import {
  teamDeclarationListSchema,
  validateDeclarationArtifact,
  type DeclarationArtifact,
  type DeclarationArtifactIdentity,
  type DeclarationSubmission,
} from './declarationArtifacts';

type Identity = { runId: string; problemReceiptDigest: string; environmentDigest: string };
type AgentTeamProofProvenance = z.infer<typeof provenanceSchema>;
export type AgentTeamProofDelivery = Readonly<
  Identity & {
    schema: 'theorem-os.agent-team-proof-delivery.v1';
    id: string;
    agentId: string;
    sourceWorktree: string;
    seedCommit: string;
    commit: string;
    sourceDigest: string;
    declarations: DeclarationSubmission['declarations'];
    artifacts: readonly DeclarationArtifact[];
    changes: readonly DeclarationChange[];
    imports: readonly { file: string; module: string }[];
    inferredHelperTypes?: string[];
    provenance?: AgentTeamProofProvenance;
  }
>;
export type AgentTeamProofAdoption = Readonly<
  Identity & {
    schema: 'theorem-os.agent-team-proof-adoption.v1';
    id: string;
    deliveryId: string;
    beforeCommit: string;
    commit: string;
    sourceDigest: string;
    artifacts: readonly DeclarationArtifact[];
  }
>;
type AdoptionLocation = {
  state: DeclarationArtifactIdentity;
  worktree: string;
  expectedCommit: string;
  evidenceDirectory: string;
};
const hash = z.string().regex(/^[a-f0-9]{64}$/u),
  commitHash = z.string().regex(/^(?:[a-f0-9]{40}|[a-f0-9]{64})$/u);
const identitySchema = { runId: z.string().min(1), problemReceiptDigest: hash, environmentDigest: hash };
const provenanceSchema = z
  .object({
    objectiveRevision: z.number().int().positive().optional(),
    objectiveDigest: hash.optional(),
    taskId: z.string().min(1).optional(),
    workKind: z.enum(['research', 'proof', 'independent-reconstruction', 'review', 'assembly']).optional(),
    spawnHistory: teamSpawnHistory.optional(),
    exposures: z
      .array(
        z
          .object({
            deliveryId: hash,
            agentId: z.string().min(1),
            taskId: z.string().min(1),
            commit: commitHash,
            kind: teamExposureKind,
            at: z.string().min(1),
          })
          .strict(),
      )
      .optional(),
  })
  .strict();
const deliverySchema = z
  .object({
    schema: z.literal('theorem-os.agent-team-proof-delivery.v1'),
    id: hash,
    ...identitySchema,
    agentId: z.string().trim().min(1).max(1000),
    sourceWorktree: z.string().min(1),
    seedCommit: commitHash,
    commit: commitHash,
    sourceDigest: hash,
    declarations: teamDeclarationListSchema,
    artifacts: z.array(z.unknown()).min(1),
    changes: z.array(
      z
        .object({
          file: z.string(),
          name: z.string(),
          before: z.string().optional(),
          after: z.string(),
          beforeName: z.string().optional(),
          afterName: z.string().optional(),
          tail: z.string().optional(),
        })
        .strict(),
    ),
    imports: z.array(z.object({ file: z.string(), module: z.string() }).strict()),
    inferredHelperTypes: z.array(z.string()).optional(),
    provenance: provenanceSchema.optional(),
  })
  .strict();
const adoptionSchema = z
  .object({
    schema: z.literal('theorem-os.agent-team-proof-adoption.v1'),
    id: hash,
    ...identitySchema,
    deliveryId: hash,
    beforeCommit: commitHash,
    commit: commitHash,
    sourceDigest: hash,
    artifacts: z.array(z.unknown()).min(1),
  })
  .strict();
const fail = (reason: string): never => {
  throw new Error(`math_agent_team_proof_${reason}`);
};
const identityOf = (state: DeclarationArtifactIdentity): Identity => ({
  runId: state.runId,
  problemReceiptDigest: state.problem.receiptDigest,
  environmentDigest: state.environmentDigest,
});
const recordId = ({ id: _id, ...record }: { id: string }) => mathDigest(canonicalMathJson(record));
const sameIdentity = (record: Identity, state: DeclarationArtifactIdentity) =>
  canonicalMathJson(identityOf(state)) ===
  canonicalMathJson({
    runId: record.runId,
    problemReceiptDigest: record.problemReceiptDigest,
    environmentDigest: record.environmentDigest,
  });

function validateDelivery(value: unknown, state: DeclarationArtifactIdentity): AgentTeamProofDelivery {
  const parsed = deliverySchema.parse(value),
    artifacts = parsed.artifacts.map(validateDeclarationArtifact);
  const delivery = { ...parsed, artifacts } as AgentTeamProofDelivery;
  if (recordId(delivery) !== delivery.id || !sameIdentity(delivery, state)) return fail('delivery_identity_changed');
  if (
    delivery.inferredHelperTypes?.some(
      key =>
        !delivery.declarations.some(
          declaration =>
            key === declaration.file + '\0' + declaration.name &&
            !state.problem.declarations[declaration.file]?.some(
              original => original.name === declaration.name || original.name === declaration.name.split('.').at(-1),
            ),
        ),
    )
  )
    return fail('delivery_evidence_changed');
  if (
    artifacts.length !== delivery.declarations.length ||
    artifacts.some(
      (artifact, index) =>
        !sameIdentity(artifact, state) ||
        artifact.proof.commit !== delivery.commit ||
        artifact.proof.sourceDigest !== delivery.sourceDigest ||
        canonicalMathJson(artifact.declaration) !== canonicalMathJson(delivery.declarations[index]),
    )
  )
    return fail('delivery_evidence_changed');
  return delivery;
}

/** Restored evidence is history; integration always checks the selected declarations again. */
export function readAgentTeamProofDelivery(file: string, state: DeclarationArtifactIdentity): AgentTeamProofDelivery {
  assertMathCanonicalPath(file);
  return validateDelivery(JSON.parse(readMathText(file)), state);
}

function evidenceFile(
  input: Pick<AdoptionLocation, 'state' | 'evidenceDirectory'>,
  kind: 'adoptions' | 'adoption-intents',
  id: string,
  worktree: string,
): string {
  assertMathCanonicalPath(input.evidenceDirectory);
  if ([input.state.problem.workspace, worktree].some(root => isMathPathWithin(root, input.evidenceDirectory)))
    return fail('evidence_inside_source_workspace');
  const file = path.join(input.evidenceDirectory, kind, `${id}.json`);
  assertMathCanonicalPath(file);
  return file;
}

const intentId = (input: AdoptionLocation, delivery: AgentTeamProofDelivery) =>
  mathDigest(
    canonicalMathJson({
      ...identityOf(input.state),
      worktree: input.worktree,
      deliveryId: delivery.id,
      beforeCommit: input.expectedCommit,
    }),
  );

function validateAdoption(
  value: unknown,
  state: DeclarationArtifactIdentity,
  delivery: AgentTeamProofDelivery,
): AgentTeamProofAdoption {
  const parsed = adoptionSchema.parse(value),
    artifacts = parsed.artifacts.map(validateDeclarationArtifact);
  const adoption = { ...parsed, artifacts } as AgentTeamProofAdoption;
  if (recordId(adoption) !== adoption.id || !sameIdentity(adoption, state) || adoption.deliveryId !== delivery.id)
    return fail('adoption_identity_changed');
  if (
    artifacts.length !== delivery.declarations.length ||
    artifacts.some(
      (artifact, index) =>
        !sameIdentity(artifact, state) ||
        artifact.proof.commit !== adoption.commit ||
        artifact.proof.sourceDigest !== adoption.sourceDigest ||
        canonicalMathJson(artifact.declaration) !== canonicalMathJson(delivery.declarations[index]),
    )
  )
    return fail('adoption_evidence_changed');
  return adoption;
}

function readIntent(input: AdoptionLocation, delivery: AgentTeamProofDelivery): AgentTeamProofAdoption | undefined {
  const id = intentId(input, delivery),
    file = evidenceFile(input, 'adoption-intents', id, input.worktree);
  if (!fs.existsSync(file)) return;
  const intent = z
    .object({
      schema: z.literal('theorem-os.agent-team-proof-adoption-intent.v1'),
      id: hash,
      ...identitySchema,
      worktree: z.string(),
      adoption: z.unknown(),
    })
    .strict()
    .parse(JSON.parse(readMathText(file)));
  if (intent.id !== id || intent.worktree !== input.worktree || !sameIdentity(intent as Identity, input.state))
    return fail('adoption_intent_changed');
  const adoption = validateAdoption(intent.adoption, input.state, delivery);
  if (adoption.beforeCommit !== input.expectedCommit) return fail('adoption_intent_changed');
  return adoption;
}

/** Read the finalized checked transition, including historical journals without a receipt ID. */
export function readRecordedAgentTeamAdoption(
  input: AdoptionLocation & { commit: string; receiptId?: string },
  delivery: AgentTeamProofDelivery,
): AgentTeamProofAdoption | undefined {
  // The final receipt identifies the checked commit; the intent binds it to this receiver's worktree.
  const id = readIntent(input, delivery)?.id;
  if (!id) return;
  if (input.receiptId !== undefined && input.receiptId !== id) return fail('adoption_identity_changed');
  const file = evidenceFile(input, 'adoptions', id, input.worktree);
  const receipt = validateAdoption(JSON.parse(readMathText(file)), input.state, delivery);
  if (receipt.id !== id || receipt.commit !== input.commit || receipt.beforeCommit !== input.expectedCommit)
    return fail('adoption_identity_changed');
  return receipt;
}
