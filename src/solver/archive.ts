import { getSystemErrorName } from 'node:util';
import { nativeProcess } from '../math/nativeProcess';
import { createMathJsonCheckpointWriter, readMathJson } from '../math/mathRuntimeIo';
import { personalExpertSetSchema, type PersonalExpertSet } from './personalExperts';
import { agentTeamStateSchema, writerProcessSchema, type AgentTeamState } from './agentTeamState';
import type { SolverProblem } from './problem';
import type { ProofCheck } from './modules/evidence';
import type { SolverFailure } from './feedback';
import type { ResearchCandidate } from './modules/execution';
import type { ResearchRole } from './modules/organization';
import type { CooperationState } from './cooperationShared';
import type { MathAgentActivity } from '../runtime/agentSession';
import type { ResearchHarnessIdentity } from '../runtime/researchHarness';
import { safeFailureDiagnostic, type MathAgentFailureDiagnostic } from '../runtime/failureDiagnostic';
import { safeVerifierFailureDiagnostic, type VerifierFailureDiagnostic } from './verifierFailure';
import type { TokenBudget, UsageAccounting, RequestUsageAccounting } from './usageBudget';
import type { ContextManifest } from './contextCompiler';
import type { KnowledgeRetrievalObservation, KnowledgeUse } from './knowledgeUsage';
import { knowledgeUseSchema } from './knowledgeUsage';
import { z } from 'zod';
import { deliveryReceiptSchema } from './deliveryReceipts';
import { proofReadyRecordSchema } from './proofReady';
import type { VerificationCheckpoint } from './verificationCheckpoint';
import { proofImportRecordSchema } from './proofImportRecord';
import { proofSearchCheckpointReferenceSchema, proofSearchRecordSchema } from './proofSearchRecords';
import { researchBasisSchema, researchRecordSchema } from './researchRecords';
import { nextCheckRecordSchema } from './nextCheckContract';
import { retiredRouteSchema } from './routeControl';
import { goalProgressStateSchema } from './goalProgress';
import { MIN_TEAM_AGENTS, MAX_TEAM_AGENTS } from './teamCapacity';
import { portfolioExplorationSchema, portfolioScoutSchema, type PortfolioExploration } from './portfolioExploration';

/** A recorded dispatch observation, never a permission to dispatch or accept a proof. */
export type DispatchWaitObservation = {
  observedAt: number;
  endedAt?: number;
  planVersion?: string;
  stage:
    | 'm3-no-ready'
    | 'host-filtered'
    | 'm5-no-selection'
    | 'budget-gated'
    | 'lead-unavailable'
    | 'dependency-blocked'
    | 'dependency-running'
    | 'route-paused'
    | 'integration-queue'
    | 'synchronizing'
    | 'plan-approval'
    | 'final-review';
  gate?: 'time-limit' | 'turn-limit' | 'model-disabled';
  candidateCount: number;
  omittedCandidates: number;
  candidates: {
    taskId: string;
    taskDigest: string;
    reason:
      | 'role'
      | 'engineer'
      | 'owner'
      | 'saved-assignment'
      | 'review-independence'
      | 'running-duplicate'
      | 'preparing-type'
      | 'synchronizing'
      | 'capacity-expired'
      | 'awaiting-lead'
      | 'policy-no-selection'
      | 'dependency'
      | 'integration-queue';
  }[];
};

export type SolverWorkerState = Pick<
  SolverRunState,
  | 'worktree'
  | 'threadId'
  | 'previousThreadIds'
  | 'lastInputTokens'
  | 'lastActivity'
  | 'lastFailure'
  | 'recovery'
  | 'contextOverflow'
  | 'contextCheckpoint'
  | 'contextCheckpointBaseline'
  | 'advisoryCheckpoint'
  | 'advisoryCheckpoints'
  | 'lastContextManifest'
  | 'phase'
  | 'turns'
  | 'dispatchCounts'
  | 'usage'
  | 'usageBeforeThread'
  | 'usageAccounting'
  | 'requestUsageAccounting'
  | 'check'
  | 'candidate'
  | 'failures'
  | 'error'
  | 'verifierFailure'
  | 'writerStopUnconfirmed'
> & {
  id: string;
  role: ResearchRole;
  sessionRole?: ResearchRole;
  /** A legacy saved coordination thread is replaced once by the Lead's planning thread. */
  sessionLeadMode?: 'planning' | 'coordination';
  sessionGroupId?: string;
  sessionRouteId?: string;
  sessionTaskId?: string;
  sessionTaskVersion?: string;
  sessionTaskContextDigest?: string;
  sessionAssignmentId?: string;
  sessionStatementReview?: boolean;
  scheduling?: {
    status: 'working' | 'preparing' | 'stopping' | 'idle' | 'stopped';
    since: number;
    action?: string;
    taskId?: string;
    wait?: DispatchWaitObservation;
  };
};

export type ResearchRecovery = {
  phase: 'cooling-down' | 'retrying' | 'recovered';
  reason: string;
  cycles: number;
  startedAt: number;
  nextRetryAt: number;
  waitedMs: number;
  recoveredAt?: number;
};

/** S1: resumable records; storing a candidate never grants proof acceptance. */
export type SolverRunState = {
  schema: 'deepscientist.math.solver.v1';
  runId: string;
  problem: SolverProblem;
  taskDigest: string;
  buildDigest: string;
  environmentDigest: string;
  evaluatorDigest: string;
  providerProfile?: string;
  providerProfileDigest?: string;
  /** Absent means the historical Codex adapter; native sessions never transfer between harnesses. */
  agentHarness?: ResearchHarnessIdentity;
  methodDigest?: string;
  coordination?: 'cooperative' | 'independent';
  /** Absent for legacy runs; strategy changes require a new run and native thread. */
  researchMode?: 'skill';
  /** New Skill runs retain host workflows; absent preserves historical single-researcher semantics. */
  researchSkillWorkflow?: 'full';
  agentSessionPlan?: import('../runtime/agentSession').MathAgentSessionPlan;
  researchSkill?: { name: string; digest: string; loading: 'native' | 'file' };
  commonResearchSkill?: { name: string; digest: string; loading: 'native' | 'file' };
  researchDelegation?:
    | { mode: 'read-only'; maxAgents: number }
    | { mode: 'team'; maxAgents: number; preferredProfiles?: string[]; personalExperts?: PersonalExpertSet };
  agentTeam?: AgentTeamState;
  portfolioExploration?: PortfolioExploration;
  teamUsage?: Record<string, unknown>;
  writerProcess?: import('../runtime/harnessProcess').HarnessProcessIdentity;
  nativeAgents?: z.infer<typeof archivedNativeAgentSchema>[];
  /** A stopped writer's check/consumption resumes before any new model dispatch. */
  pendingDeclarationCheck?: { commit: string; requestDigest: string; phase?: 'completed' };
  /** Stopped research sources must finish freezing even if the host exits before journaling their checks. */
  pendingResearchFreeze?: {
    commit: string;
    sourceDigest: string;
    problemReceiptDigest: string;
    environmentDigest: string;
  };
  /** Independent acceptance of a frozen whole-proof candidate does not need another model turn. */
  pendingProofCheck?: { commit: string; sourceDigest: string; problemReceiptDigest: string; environmentDigest: string };
  /** Workers wait after the first accepted plan until a human approves that exact version. */
  planApproval?: boolean;
  moduleConfiguration?: { id: string; versions: Record<string, string> };
  retrievalDigest?: string;
  knowledgeDigest?: string;
  libraryCatalogDigest?: string;
  continuationDigest?: string;
  pendingContinuationSource?: string;
  knowledgeRetrievals?: { dropped: number; observations: KnowledgeRetrievalObservation[] };
  knowledgeUses?: (KnowledgeUse & { workerId: string; commit: string })[];
  model: string;
  effort: string;
  worktree: string;
  threadId?: string;
  previousThreadIds?: string[];
  lastInputTokens?: number;
  lastActivity?: MathAgentActivity & { at: number };
  lastFailure?: { at: number; reason: string; taskId?: string; diagnostic?: MathAgentFailureDiagnostic };
  /** This workspace cannot host another writer without independent recovery. */
  writerStopUnconfirmed?: { at: number; reason: string };
  recovery?: ResearchRecovery;
  contextOverflow?: { maxOptionalContextBytes: number; failedFreshContextDigests: string[] };
  /** A checkpoint request is scheduling evidence only; it never grants proof acceptance. */
  contextCheckpoint?: {
    threadId: string;
    requestedAt: number;
    notesDigest?: string;
    deferredAt?: number;
    requestId?: string;
    publishedNotesDigest?: string;
    publishedAt?: number;
    rejection?: { file: string; offset: number; reason: string };
  };
  contextCheckpointBaseline?: { threadId: string; notesDigest?: string };
  /** Current responsibility projection, retained for older archives and Lead pause accounting. */
  advisoryCheckpoint?: { scope: string; noProgressStreak: number; contentDigest?: string; inputDigest?: string };
  /** Research scheduling history survives intervening responsibilities; it never grants proof acceptance. */
  advisoryCheckpoints?: Record<string, { noProgressStreak: number; contentDigest?: string; inputDigest?: string }>;
  lastContextManifest?: ContextManifest;
  phase: 'prepared' | 'running' | 'checking' | 'evaluating' | 'finished';
  turns: number;
  /** Dispatches are scheduling events, not equal units of computation. */
  dispatchCounts?: Partial<Record<'planning' | 'research' | 'proof' | 'review', number>>;
  solveStartedAt?: number;
  solveFinishedAt?: number;
  /** Pre-model trial. A commit records a whole-proof M2 pass; S3 decides final acceptance. */
  originalTacticsEnabled?: true;
  /** New solo runs may check a native edit while the model continues reasoning. */
  /** Read only for runs that pinned the former saved-edit precheck. */
  savedEditChecks?: true;
  compactSoloResearch?: true;
  originalTacticAttempt?: { durationMs: number; commit?: string };
  /** Wall time excluded from this solve's execution allowance while waiting for human approval. */
  solveWaitingMs?: number;
  verificationCheckpoints?: VerificationCheckpoint[];
  usage?: Record<string, unknown>;
  usageBeforeThread?: Record<string, unknown>;
  usageAccounting?: UsageAccounting;
  requestUsageAccounting?: RequestUsageAccounting;
  tokenBudget?: TokenBudget;
  /** Provider-reported tokens by the task whose turn consumed them; lead and review turns have no task. */
  taskUsage?: Record<string, Record<string, number>>;
  check?: ProofCheck;
  candidate?: ResearchCandidate;
  failures?: SolverFailure[];
  error?: string;
  /** Last fatal check diagnosis; recorded evidence never grants proof acceptance. */
  verifierFailure?: VerifierFailureDiagnostic;
  workerCount?: number;
  workers?: SolverWorkerState[];
  cooperation?: CooperationState;
  winningWorker?: string;
};

const phase = z.enum(['prepared', 'running', 'checking', 'evaluating', 'finished']);
const count = z.number().int().nonnegative();
const record = z.record(z.unknown());
const safeCount = count.max(Number.MAX_SAFE_INTEGER);
const dispatchWaitObservation = z
  .object({
    observedAt: safeCount,
    endedAt: safeCount.optional(),
    planVersion: z.string().optional(),
    stage: z.enum([
      'm3-no-ready',
      'host-filtered',
      'm5-no-selection',
      'budget-gated',
      'lead-unavailable',
      'dependency-blocked',
      'dependency-running',
      'route-paused',
      'integration-queue',
      'synchronizing',
      'plan-approval',
      'final-review',
    ]),
    gate: z.enum(['time-limit', 'turn-limit', 'model-disabled']).optional(),
    candidateCount: safeCount,
    omittedCandidates: safeCount,
    candidates: z
      .array(
        z.object({
          taskId: z.string(),
          taskDigest: z.string(),
          reason: z.enum([
            'role',
            'engineer',
            'owner',
            'saved-assignment',
            'review-independence',
            'running-duplicate',
            'preparing-type',
            'synchronizing',
            'capacity-expired',
            'awaiting-lead',
            'policy-no-selection',
            'dependency',
            'integration-queue',
          ]),
        }),
      )
      .max(16),
  })
  .refine(value => value.candidateCount === value.candidates.length + value.omittedCandidates);
const planPublication = z.object({
  nonce: z.string().min(1),
  file: z.string().regex(/^DELIVERIES-[a-f0-9]{64}\.jsonl$/u),
  offset: safeCount,
  eventDigest: z.string().regex(/^[a-f0-9]{64}$/u),
  baseVersion: z.string(),
  planVersion: z.string(),
  acceptedAt: safeCount,
  finalized: z.boolean().optional(),
});
const knowledgeDiagnostic = z.object({
  authority: z.literal('advisory-lean-process'),
  sourceDigest: z.string(),
  environmentDigest: z.string(),
  toolIdentity: z.string(),
  artifact: z.object({ path: z.string(), digest: z.string() }),
  file: z.string(),
  line: z.number().int().positive(),
  column: safeCount,
});
const usageAccounting = z
  .object({ startedTurns: safeCount, reportedTurns: safeCount, pending: z.boolean(), incomplete: z.boolean() })
  .refine(value => value.reportedTurns <= value.startedTurns);
export const requestUsageAccountingSchema = z
  .object({
    startedRequests: safeCount,
    reportedRequests: safeCount,
    pendingRequests: safeCount,
    incomplete: z.boolean(),
    nativeUsageObserved: z.boolean().optional(),
    receipts: z
      .array(
        z.object({
          requestId: z.string().min(1),
          source: z.enum(['chat-completions-bridge', 'responses-relay', 'native-model-relay']).optional(),
          runId: z.string().optional(),
          sessionId: z.string().optional(),
          taskId: z.string().optional(),
          threadId: z.string().optional(),
          startedAt: safeCount,
          settledAt: safeCount.optional(),
          status: z.enum(['pending', 'reported', 'missing']),
          outcome: z.enum(['completed', 'failed', 'cancelled', 'interrupted', 'unknown']).optional(),
          missingReason: z
            .enum([
              'provider-usage-missing',
              'provider-usage-invalid',
              'upstream-http-error',
              'upstream-transport-error',
              'request-cancelled',
              'response-not-terminal',
              'resumed-without-receipt',
              'unknown',
            ])
            .optional(),
          providerRequestId: z.string().optional(),
          usage: z
            .object({
              inputTokens: safeCount,
              outputTokens: safeCount,
              totalTokens: safeCount,
              cachedInputTokens: safeCount.optional(),
              reasoningOutputTokens: safeCount.optional(),
            })
            .optional(),
        }),
      )
      .optional(),
  })
  .refine(
    value =>
      value.reportedRequests <= value.startedRequests &&
      value.pendingRequests <= value.startedRequests - value.reportedRequests,
  );
const tokenBudget = z.object({
  maxTotalTokens: safeCount,
  enforcement: z.enum(['provider-observed-dispatch-limit', 'provider-observed-upstream-request-limit']),
  status: z.enum(['unlimited', 'available', 'exhausted', 'usage-unavailable']),
  reportedTotalTokens: safeCount.nullable(),
  usageComplete: z.boolean(),
  overrunTokens: safeCount.nullable(),
  reason: z.enum(['math_total_token_limit', 'math_model_usage_unavailable']).optional(),
});
const taskReference = z.object({ taskId: z.string(), taskDigest: z.string() });
const declarationReference = z.object({ name: z.string(), file: z.string() });
const knowledgeUse = knowledgeUseSchema;
const proofReferences = z.object({
  sourceCommit: z.string(),
  environmentDigest: z.string(),
  contextDigest: z.string(),
  scope: z.literal('statement').optional(),
  root: declarationReference,
  inputs: z.array(z.object({ file: z.string(), name: z.string().optional(), digest: z.string() })),
  tasks: z.array(taskReference).optional(),
  statement: z.array(declarationReference),
  proof: z.array(declarationReference),
});
const check = z
  .object({
    commit: z.string().min(1),
    sourceDigest: z.string().min(1),
    passed: z.boolean(),
    taskDigest: z.string().optional(),
    conditions: z.array(taskReference).optional(),
    references: proofReferences.optional(),
    projection: z
      .object({
        environmentDigest: z.string().min(1),
        problemReceiptDigest: z.string().min(1),
        sourceDigest: z.string().min(1),
      })
      .optional(),
    changes: z.array(z.object({ file: z.string(), name: z.string(), after: z.string() }).passthrough()).optional(),
    verification: z
      .object({
        status: z.enum(['kernel_verified', 'failed', 'blocked', 'unavailable']),
        targetCommit: z.string().optional(),
        results: z.array(record),
      })
      .passthrough(),
  })
  .passthrough();
const advisoryCheckpoint = z.object({
  noProgressStreak: safeCount,
  contentDigest: z
    .string()
    .regex(/^[a-f0-9]{64}$/u)
    .optional(),
  inputDigest: z
    .string()
    .regex(/^[a-f0-9]{64}$/u)
    .optional(),
});
// Historical investigator observations are archive data.
const archivedNativeAgentSchema = z.object({
  threadId: z.string().min(1),
  parentThreadId: z.string().min(1),
  startedAt: safeCount,
  updatedAt: safeCount,
  status: z.enum(['running', 'completed', 'errored', 'interrupted', 'stopped', 'unknown']),
  usage: record.optional(),
  message: z.string().optional(),
  stoppedAt: safeCount.optional(),
  dispatch: z.literal('host-mediated-native-threads').optional(),
  callId: z.string().optional(),
  parentTurnId: z.string().optional(),
  turnId: z.string().optional(),
  question: z.string().optional(),
  permissionProfile: z.literal('math-investigator').optional(),
});

const research = z
  .object({
    worktree: z.string().min(1),
    phase,
    turns: count,
    threadId: z.string().optional(),
    dispatchCounts: z
      .object({
        planning: count.optional(),
        research: count.optional(),
        proof: count.optional(),
        review: count.optional(),
      })
      .optional(),
    solveStartedAt: count.optional(),
    solveFinishedAt: count.optional(),
    solveWaitingMs: count.optional(),
    previousThreadIds: z.array(z.string()).optional(),
    lastInputTokens: count.optional(),
    check: check.optional(),
    lastActivity: z
      .object({ at: count, event: z.string().min(1).max(64), itemType: z.string().max(64).optional() })
      .optional(),
    lastFailure: z
      .object({
        at: count,
        reason: z.string(),
        taskId: z.string().optional(),
        diagnostic: z.unknown().transform(safeFailureDiagnostic).optional(),
      })
      .optional(),
    writerStopUnconfirmed: z.object({ at: safeCount, reason: z.string().min(1) }).optional(),
    recovery: z
      .object({
        phase: z.enum(['cooling-down', 'retrying', 'recovered']),
        reason: z.string(),
        cycles: safeCount.min(1),
        startedAt: safeCount,
        nextRetryAt: safeCount,
        waitedMs: safeCount,
        recoveredAt: safeCount.optional(),
      })
      .optional(),
    contextOverflow: z
      .object({
        maxOptionalContextBytes: safeCount,
        failedFreshContextDigests: z.array(z.string().regex(/^[a-f0-9]{64}$/u)),
      })
      .optional(),
    contextCheckpoint: z
      .object({
        threadId: z.string().min(1),
        requestedAt: safeCount,
        deferredAt: safeCount.optional(),
        notesDigest: z
          .string()
          .regex(/^[a-f0-9]{64}$/u)
          .optional(),
        requestId: z.string().min(1).optional(),
        publishedNotesDigest: z
          .string()
          .regex(/^[a-f0-9]{64}$/u)
          .optional(),
        publishedAt: safeCount.optional(),
        rejection: z
          .object({
            file: z.string().regex(/^DELIVERIES-[a-f0-9]{64}\.jsonl$/u),
            offset: safeCount,
            reason: z.string().min(1),
          })
          .optional(),
      })
      .optional(),
    contextCheckpointBaseline: z
      .object({
        threadId: z.string().min(1),
        notesDigest: z
          .string()
          .regex(/^[a-f0-9]{64}$/u)
          .optional(),
      })
      .optional(),
    advisoryCheckpoint: advisoryCheckpoint.extend({ scope: z.string().regex(/^[a-f0-9]{64}$/u) }).optional(),
    advisoryCheckpoints: z.record(z.string().regex(/^[a-f0-9]{64}$/u), advisoryCheckpoint).optional(),
    usage: record.optional(),
    usageBeforeThread: record.optional(),
    usageAccounting: usageAccounting.optional(),
    requestUsageAccounting: requestUsageAccountingSchema.optional(),
    tokenBudget: tokenBudget.optional(),
    candidate: record.optional(),
    failures: z.array(record).optional(),
    error: z.string().optional(),
    verifierFailure: z.unknown().transform(safeVerifierFailureDiagnostic).optional(),
  })
  .passthrough();
const role = z.enum(['lead', 'researcher', 'prover', 'engineer', 'reviewer']);
const task = z
  .object({
    id: z.string().min(1),
    kind: z.enum(['research', 'sketch', 'lemma', 'goal']),
    objective: z.string(),
    dependsOn: z.array(z.string()),
    revision: count,
  })
  .passthrough();
const connectionCheck = z
  .object({
    schema: z.literal('theorem-os.consumer-connection.v1'),
    consumer: taskReference,
    inputs: z.array(taskReference).min(1),
    seedCommit: z.string().min(1),
    dependenciesDigest: z.string().min(1),
    assumedInputs: z.array(taskReference).optional(),
    workerId: z.string().min(1).optional(),
    assignmentId: z.string().optional(),
    routeId: z.string().optional(),
    routesDigest: z.string().min(1),
    problemReceiptDigest: z.string().min(1),
    environmentDigest: z.string().min(1),
    basisDigest: z.string().min(1),
  })
  .strict();
const taskRecord = z
  .object({
    task,
    status: z.enum(['pending', 'running', 'blocked', 'conditional', 'delivered', 'integrated', 'completed']),
    nextCheckId: z
      .string()
      .regex(/^[a-f0-9]{64}$/u)
      .optional(),
    capacityExploration: z
      .object({
        schema: z.literal('theorem-os.capacity-exploration.v1'),
        targetTaskId: z.string(),
        targetTaskDigest: z.string().regex(/^[a-f0-9]{64}$/u),
        inputDigest: z.string().regex(/^[a-f0-9]{64}$/u),
        focus: z.enum(['construction', 'interface', 'decomposition', 'boundary']),
        workerId: z.string(),
        taskDigest: z.string().regex(/^[a-f0-9]{64}$/u),
        environmentDigest: z.string(),
        problemReceiptDigest: z.string(),
      })
      .strict()
      .optional(),
    typePreflight: z
      .object({
        status: z.enum(['elaborated', 'invalid', 'deferred', 'unavailable']),
        inputDigest: z.string(),
        reason: z.string(),
        taskDigest: z.string(),
        context: z.string().optional(),
        type: z.string().optional(),
        artifact: z.object({ path: z.string(), digest: z.string() }).optional(),
        projectionReuse: z
          .object({
            originInputDigest: z.string().regex(/^[a-f0-9]{64}$/u),
            originSourceDigest: z.string().regex(/^[a-f0-9]{64}$/u),
            sourceDigest: z.string().regex(/^[a-f0-9]{64}$/u),
            projectionDigest: z.string().regex(/^[a-f0-9]{64}$/u),
          })
          .strict()
          .optional(),
        evidence: z.literal('advisory-type-elaboration'),
        proofAcceptance: z.literal('not-assessed'),
      })
      .refine(
        value => !value.projectionReuse || value.status === 'elaborated',
        'Only successful advisory elaboration can reuse a projection',
      )
      .optional(),
    pendingValidation: z
      .object({
        id: z.string().min(1),
        taskDigest: z.string().min(1),
        canonicalCommit: z.string().min(1),
        environmentDigest: z.string().min(1),
        problemReceiptDigest: z.string().min(1),
        proof: z.boolean().optional(),
      })
      .optional(),
    researchCompletion: researchRecordSchema.optional(),
    connectionCheckpoint: z
      .object({
        basisDigest: z.string().regex(/^[a-f0-9]{64}$/u),
        inputDigest: z.string().regex(/^[a-f0-9]{64}$/u),
        outputDigest: z.string().regex(/^[a-f0-9]{64}$/u),
        leadDeliveryId: z.string().min(1).optional(),
        leadWake: safeCount.optional(),
      })
      .strict()
      .optional(),
    attempts: count,
    proof: check.optional(),
    integratedCheck: check.optional(),
    assignment: z
      .object({
        taskId: z.string(),
        taskDigest: z.string(),
        workerId: z.string(),
        seedCommit: z.string(),
        assignmentId: z.string().optional(),
        connectionCheck: connectionCheck.optional(),
        researchBasis: researchBasisSchema.optional(),
        feasibilityInputDigest: z
          .string()
          .regex(/^[a-f0-9]{64}$/u)
          .optional(),
        canonicalProbe: z
          .object({
            evidence: z.literal('advisory-canonical-check'),
            proofAcceptance: z.literal('not-accepted'),
            sourceCommit: z.string().min(1),
            environmentDigest: z.string().min(1),
            verificationStatus: z.enum(['kernel_verified', 'failed', 'blocked', 'unavailable']),
            receiptIds: z.array(z.string()),
            feedback: z.string().max(2000),
          })
          .strict()
          .optional(),
      })
      .passthrough()
      .optional(),
  })
  .passthrough();
const routeBlocker = z.object({
  id: z.string(),
  taskId: z.string(),
  groupId: z.string(),
  taskDigest: z.string(),
  routeId: z.string().optional(),
  mechanism: z.string(),
  scope: z.string(),
  evidenceStatus: z.literal('advisory'),
  evidenceRefs: z.array(z.string()),
  reopenOn: z.array(
    z.discriminatedUnion('kind', [
      z.object({ kind: z.literal('contract-changed') }),
      z.object({ kind: z.literal('environment-changed') }),
      z.object({ kind: z.literal('dependency-checked'), taskId: z.string() }),
    ]),
  ),
  basis: z.object({
    contractDigest: z.string(),
    environmentDigest: z.string(),
    dependencies: z.record(
      z.object({
        contractDigest: z.string(),
        evidenceDigest: z.string().optional(),
      }),
    ),
  }),
  fingerprint: z.string(),
  count: safeCount.min(1),
  status: z.enum(['open', 'parked', 'reopened', 'superseded']),
  createdAt: count,
  updatedAt: count,
  reopenedReason: z.string().optional(),
});
const recordedObligation = z.object({
  taskId: z.string(),
  taskDigest: z.string(),
  kind: z.enum(['lemma', 'goal']),
  groupId: z.string(),
  recordedProof: z.enum(['none', 'stale', 'failed', 'unverified', 'conditional', 'checked']),
  closed: z.boolean(),
  conditions: z.array(taskReference),
  referenceCoverage: z.enum(['available', 'missing']),
  evidenceDigest: z.string().optional(),
});
const frontierItem = z.object({ taskId: z.string(), taskDigest: z.string().nullable() });
const goalFrontier = z.object({
  taskId: z.string(),
  taskDigest: z.string(),
  closed: z.boolean(),
  frontier: z.array(frontierItem),
  missingDependencies: z.array(z.string()),
  routeCombination: z.literal('any').optional(),
  alternatives: z
    .array(
      z.object({
        routeId: z.string(),
        frontier: z.array(frontierItem),
        missingDependencies: z.array(z.string()),
        parkedBy: z.array(z.string()).optional(),
      }),
    )
    .optional(),
});
const recordedBlocker = routeBlocker.omit({ fingerprint: true, count: true, createdAt: true, updatedAt: true });
const routeStatus = z.enum(['none', 'conditional', 'checked', 'stale', 'unverified']);
const recordedRoute = z.object({
  evidence: z.literal('recorded-not-replayed'),
  routeId: z.string(),
  targetTaskId: z.string(),
  prerequisiteTaskIds: z.array(z.string()),
  closingTaskId: z.string(),
  closingType: z.string().nullable(),
  prerequisiteStatuses: z.array(z.object({ taskId: z.string(), status: routeStatus })),
  remainingPrerequisiteTaskIds: z.array(z.string()),
  closingStatus: routeStatus,
  ready: z.boolean(),
  targetStatus: routeStatus,
  connection: z.enum(['closed-by-original-check', 'awaiting-original-check']),
  referenceCoverageMissing: z.array(z.string()),
  parkedBy: z.array(z.string()).optional(),
});
const recordedAdvisory = z.object({
  taskId: z.string(),
  taskDigest: z.string(),
  kind: z.enum(['research', 'sketch']),
  completed: z.boolean(),
  findingDigest: z.string().optional(),
});
const change = <T extends z.ZodTypeAny>(item: T) => z.object({ before: item, after: item });
const progressSnapshot = z.object({
  schema: z.literal('theoremos.obligation-snapshot.v1'),
  evidence: z.literal('recorded-not-replayed'),
  acceptance: z.literal('not-assessed'),
  digest: z.string(),
  environmentDigest: z.string().optional(),
  obligations: z.array(recordedObligation),
  goals: z.array(goalFrontier),
  blockers: z.array(recordedBlocker),
  routes: z.array(recordedRoute),
  advisory: z.array(recordedAdvisory),
});
const progressReceipt = z.object({
  schema: z.literal('theoremos.obligation-progress.v1'),
  evidence: z.literal('recorded-not-replayed'),
  acceptance: z.literal('not-assessed'),
  kind: z.enum(['baseline', 'transition']),
  at: count,
  beforeDigest: z.string().optional(),
  afterDigest: z.string(),
  environmentChanged: z.boolean(),
  obligations: z.object({
    new: z.array(recordedObligation),
    closed: z.array(change(recordedObligation)),
    reopened: z.array(change(recordedObligation)),
    removed: z.array(recordedObligation),
    changed: z.array(change(recordedObligation)),
  }),
  goalFrontiers: z.array(
    z.object({ goalId: z.string(), before: goalFrontier.optional(), after: goalFrontier.optional() }),
  ),
  blockers: z.object({
    new: z.array(recordedBlocker),
    parked: z.array(change(recordedBlocker)),
    reopened: z.array(change(recordedBlocker)),
    superseded: z.array(change(recordedBlocker)),
    removed: z.array(recordedBlocker),
    changed: z.array(change(recordedBlocker)),
  }),
  routes: z.array(z.object({ routeId: z.string(), before: recordedRoute.optional(), after: recordedRoute.optional() })),
  advisory: z.object({
    proposed: z.array(recordedAdvisory),
    completed: z.array(change(recordedAdvisory)),
    reopened: z.array(change(recordedAdvisory)),
    removed: z.array(recordedAdvisory),
    changed: z.array(change(recordedAdvisory)),
  }),
});
export const runState = research.extend({
  schema: z.literal('deepscientist.math.solver.v1'),
  runId: z.string().min(1),
  problem: z.object({ workspace: z.string(), receiptDigest: z.string() }).passthrough(),
  taskDigest: z.string(),
  buildDigest: z.string(),
  environmentDigest: z.string(),
  evaluatorDigest: z.string(),
  continuationDigest: z
    .string()
    .regex(/^[a-f0-9]{64}$/u)
    .optional(),
  pendingContinuationSource: z.string().min(1).optional(),
  providerProfile: z.string().optional(),
  providerProfileDigest: z
    .string()
    .regex(/^[a-f0-9]{64}$/u)
    .optional(),
  agentHarness: z
    .object({
      id: z.enum(['codex', 'claude-code', 'opencode', 'cli']),
      executable: z.string().min(1),
      executableDigest: z.string().regex(/^[a-f0-9]{64}$/u),
      profile: z.string().min(1),
      configurationDigest: z.string().regex(/^[a-f0-9]{64}$/u),
    })
    .strict()
    .optional(),
  model: z.string(),
  effort: z.string(),
  workerCount: z.number().int().positive().optional(),
  originalTacticsEnabled: z.literal(true).optional(),
  savedEditChecks: z.literal(true).optional(),
  compactSoloResearch: z.literal(true).optional(),
  originalTacticAttempt: z.object({ durationMs: safeCount, commit: z.string().min(1).optional() }).optional(),
  taskUsage: z.record(z.record(safeCount)).optional(),
  verificationCheckpoints: z
    .array(
      z
        .object({
          key: z.string().regex(/^[a-f0-9]{64}$/u),
          timeoutMs: safeCount,
          attempts: safeCount,
          at: safeCount,
          targetCommit: z.string(),
          receiptIds: z.array(z.string()),
        })
        .strict(),
    )
    .max(32)
    .optional(),
  knowledgeDigest: z
    .string()
    .regex(/^[a-f0-9]{64}$/u)
    .optional(),
  libraryCatalogDigest: z
    .string()
    .regex(/^[a-f0-9]{64}$/u)
    .optional(),
  knowledgeRetrievals: z
    .object({
      dropped: safeCount,
      observations: z.array(
        z.object({
          sectionId: z.string(),
          catalogDigest: z.string(),
          searchInputDigest: z.string(),
          searchSource: z
            .enum(['closed-task-type', 'frozen-source-header', 'research-objective', 'residual-goal'])
            .optional(),
          diagnostic: knowledgeDiagnostic.optional(),
          consumer: z.object({
            taskId: z.string().optional(),
            taskDigest: z.string().optional(),
            theoremName: z.string().optional(),
            proofPath: z.string().optional(),
          }),
          candidateIds: z.array(z.string()),
          routeFindingIds: z.array(z.string()),
          included: z.boolean(),
          omissionReason: z.string().optional(),
          searchCandidateIds: z.array(z.string()).optional(),
          relevantCandidateIds: z.array(z.string()).optional(),
          residualSearches: z
            .array(
              z.object({
                inputDigest: z.string(),
                diagnostic: knowledgeDiagnostic,
                caseLabel: z.string().optional(),
                localContext: z.enum(['closed-for-retrieval', 'target-only', 'no-locals']),
                fallbackReason: z.string().optional(),
                searched: z.boolean(),
                candidateIds: z.array(z.string()),
              }),
            )
            .optional(),
          residualOmissions: z
            .array(z.object({ count: safeCount, reason: z.literal('diagnostic-reader-budget') }))
            .optional(),
          workerId: z.string(),
          workerTurn: safeCount,
          runTurn: safeCount,
          contextDigest: z.string(),
          at: safeCount,
        }),
      ),
    })
    .optional(),
  knowledgeUses: z.array(knowledgeUse.extend({ workerId: z.string(), commit: z.string() })).optional(),
  coordination: z.enum(['cooperative', 'independent']).optional(),
  researchMode: z.literal('skill').optional(),
  researchSkillWorkflow: z.literal('full').optional(),
  agentSessionPlan: z
    .object({
      schema: z.literal('theorem-os.agent-session-plan.v1'),
      harness: z.enum(['codex', 'claude-code', 'opencode', 'cli']),
      skillLoading: z.enum(['none', 'file', 'native', 'mixed']),
      roleIsolation: z.enum(['run-workspace', 'sealed-role']),
      structuredOutput: z.enum(['none', 'native-schema', 'validated-output-file']),
      continuation: z.enum(['native-session', 'source-context']),
    })
    .strict()
    .optional(),
  researchSkill: z
    .object({
      name: z.string().min(1),
      digest: z.string().regex(/^[a-f0-9]{64}$/u),
      loading: z.enum(['native', 'file']),
    })
    .strict()
    .optional(),
  commonResearchSkill: z
    .object({
      name: z.string().min(1),
      digest: z.string().regex(/^[a-f0-9]{64}$/u),
      loading: z.enum(['native', 'file']),
    })
    .strict()
    .optional(),
  researchDelegation: z
    .discriminatedUnion('mode', [
      z
        .object({
          mode: z.literal('team'),
          maxAgents: z.number().int().min(MIN_TEAM_AGENTS).max(MAX_TEAM_AGENTS),
          preferredProfiles: z.array(z.string().min(1)).nonempty().optional(),
          personalExperts: personalExpertSetSchema.optional(),
        })
        .strict(),
      z.object({ mode: z.literal('read-only'), maxAgents: z.number().int().min(2).max(4) }).strict(),
    ])
    .optional(),
  agentTeam: agentTeamStateSchema.optional(),
  teamUsage: record.optional(),
  writerProcess: writerProcessSchema.optional(),
  portfolioExploration: portfolioExplorationSchema
    .extend({
      scouts: z
        .array(
          portfolioScoutSchema.extend({
            usageAccounting: usageAccounting.optional(),
            requestUsageAccounting: requestUsageAccountingSchema.optional(),
          }),
        )
        .max(3),
    })
    .optional(),
  nativeAgents: z.array(archivedNativeAgentSchema).optional(),
  pendingDeclarationCheck: z
    .object({
      commit: z.string().regex(/^[a-f0-9]{40,64}$/u),
      requestDigest: z.string().regex(/^[a-f0-9]{64}$/u),
      phase: z.literal('completed').optional(),
    })
    .strict()
    .optional(),
  pendingResearchFreeze: z
    .object({
      commit: z.string().regex(/^[a-f0-9]{40,64}$/u),
      sourceDigest: z.string().regex(/^[a-f0-9]{64}$/u),
      problemReceiptDigest: z.string().min(1),
      environmentDigest: z.string().min(1),
    })
    .strict()
    .optional(),
  pendingProofCheck: z
    .object({
      commit: z.string().regex(/^[a-f0-9]{40,64}$/u),
      sourceDigest: z.string().regex(/^[a-f0-9]{64}$/u),
      problemReceiptDigest: z.string().min(1),
      environmentDigest: z.string().min(1),
    })
    .strict()
    .optional(),
  planApproval: z.boolean().optional(),
  workers: z
    .array(
      research.extend({
        id: z.string(),
        role,
        sessionRole: role.optional(),
        sessionLeadMode: z.enum(['planning', 'coordination']).optional(),
        sessionGroupId: z.string().optional(),
        sessionRouteId: z.string().optional(),
        sessionTaskId: z.string().optional(),
        sessionTaskVersion: z.string().optional(),
        sessionTaskContextDigest: z.string().optional(),
        sessionAssignmentId: z.string().optional(),
        sessionStatementReview: z.boolean().optional(),
        scheduling: z
          .object({
            status: z.enum(['working', 'preparing', 'stopping', 'idle', 'stopped']),
            since: safeCount,
            action: z.string().optional(),
            taskId: z.string().optional(),
            wait: dispatchWaitObservation.optional(),
          })
          .optional(),
      }),
    )
    .optional(),
  cooperation: z
    .object({
      tasks: z.array(taskRecord),
      groups: z
        .array(
          z
            .object({
              group: z
                .object({ id: z.string(), status: z.enum(['active', 'paused', 'stopped']), revision: count })
                .passthrough(),
              turns: count,
            })
            .passthrough(),
        )
        .optional(),
      history: z
        .array(
          z
            .object({
              task,
              proof: check.optional(),
              integratedCheck: check.optional(),
              researchCompletion: researchRecordSchema.optional(),
            })
            .passthrough(),
        )
        .optional(),
      deliveries: z
        .array(
          z
            .object({
              researchRecord: researchRecordSchema.optional(),
              leadDecisionRequested: z.literal(true).optional(),
              submissionAliases: z.array(z.string().regex(/^[a-zA-Z0-9_-]{1,64}$/u)).optional(),
              searchCheckpoint: proofSearchCheckpointReferenceSchema.optional(),
            })
            .passthrough(),
        )
        .optional(),
      nextChecks: z.array(nextCheckRecordSchema).optional(),
      deliveryReceipts: z.array(deliveryReceiptSchema).optional(),
      blockers: z.array(routeBlocker).optional(),
      retiredRoutes: z.array(retiredRouteSchema).optional(),
      retiredRouteTasks: z.record(z.string()).optional(),
      proofReadyRecords: z.array(proofReadyRecordSchema).optional(),
      proofImports: z.array(proofImportRecordSchema).optional(),
      landedHelpers: z
        .array(
          z.object({
            qualifiedName: z.string(),
            file: z.string(),
            commit: z.string(),
            type: z.string(),
            kind: z.literal('definition').optional(),
            producer: z.string().optional(),
          }),
        )
        .optional(),
      proofSearchRecords: z.record(proofSearchRecordSchema).optional(),
      initialPlanPublication: planPublication.optional(),
      planPublication: planPublication.optional(),
      lastLeadPauseInputDigest: z
        .string()
        .regex(/^[a-f0-9]{64}$/u)
        .optional(),
      planApproval: z
        .object({
          requestedAt: safeCount.optional(),
          requestedVersion: z.string().optional(),
          approvedId: z.string().optional(),
          approvedVersion: z.string().optional(),
          approvedAt: safeCount.optional(),
          proofThreadSeparated: z.literal(true).optional(),
          rejections: z
            .array(
              z
                .object({
                  id: z.string(),
                  reason: z.string().max(200),
                  planVersion: z.string().optional(),
                  at: safeCount,
                })
                .strict(),
            )
            .max(16)
            .optional(),
          guidanceIds: z.array(z.string()).max(512).optional(),
          revisionAt: safeCount.optional(),
        })
        .strict()
        .optional(),
      idlePeerWake: z
        .object({
          at: safeCount,
          workerIds: z.array(z.string()).max(64),
          count: safeCount.optional(),
          episodes: z.record(z.object({ since: safeCount, at: safeCount, count: safeCount }).strict()).optional(),
        })
        .strict()
        .optional(),
      leadDecisionBasisAt: safeCount.optional(),
      goalPathStall: z
        .object({
          digest: z.string().regex(/^[a-f0-9]{64}$/u),
          active: z.boolean(),
          at: safeCount,
          goalIds: z.array(z.string()),
          taskIds: z.array(z.string()).max(16),
          answeredAt: safeCount.optional(),
          unanswered: safeCount.optional(),
          ignoredAt: safeCount.optional(),
          declined: z
            .array(z.object({ taskId: z.string(), reason: z.string().min(1).max(500), at: safeCount }).strict())
            .max(16)
            .optional(),
        })
        .optional(),
      goalProgress: goalProgressStateSchema.optional(),
      leadWakes: z
        .object({
          requested: safeCount,
          consumed: safeCount,
          settled: safeCount,
          recent: z
            .array(z.object({ seq: safeCount, reason: z.string(), at: safeCount }))
            .max(64)
            .optional(),
        })
        .optional(),
      invalidTaskTransitions: z
        .array(z.object({ taskId: z.string(), from: z.string(), to: z.string(), cause: z.string(), at: safeCount }))
        .max(64)
        .optional(),
      capacityExplorationInputs: z
        .array(
          z
            .object({
              inputDigest: z.string().regex(/^[a-f0-9]{64}$/u),
              focus: z.enum(['construction', 'interface', 'decomposition', 'boundary']),
              targetTaskId: z.string(),
              taskId: z.string(),
            })
            .strict(),
        )
        .optional(),
      leadSeedCommit: z
        .string()
        .regex(/^[a-f0-9]{40,64}$/u)
        .optional(),
      researchDrafts: z
        .record(
          z
            .object({
              taskDigest: z.string(),
              workerId: z.string(),
              assignmentId: z.string().optional(),
              seedCommit: z.string().regex(/^[a-f0-9]{40,64}$/u),
              canonicalCommit: z
                .string()
                .regex(/^[a-f0-9]{40,64}$/u)
                .optional(),
              commit: z.string().regex(/^[a-f0-9]{40,64}$/u),
              outputDigest: z.string(),
              artifacts: record,
              feasibilityInputDigest: z
                .string()
                .regex(/^[a-f0-9]{64}$/u)
                .optional(),
              suspended: z.boolean().optional(),
              handoffNotesDigest: z
                .string()
                .regex(/^[a-f0-9]{64}$/u)
                .optional(),
            })
            .passthrough(),
        )
        .optional(),
      proofRoutes: z
        .array(
          z.object({
            id: z.string(),
            targetTaskId: z.string(),
            prerequisiteTaskIds: z.array(z.string()),
            closingTaskId: z.string(),
          }),
        )
        .optional(),
      progressSnapshot: progressSnapshot.optional(),
      progressReceipts: z.array(progressReceipt).max(64).optional(),
    })
    .passthrough()
    .optional(),
});

function archiveIO(file: string, operation: () => string): string {
  try {
    return operation();
  } catch (cause) {
    const error = cause as NodeJS.ErrnoException;
    if (typeof error.code === 'string' && /^-\d+$/.test(error.code)) {
      error.errno = Number(error.code);
      error.code = getSystemErrorName(error.errno);
      error.path = file;
      error.message = `${error.code}: ${error.message}`;
    }
    throw cause;
  }
}

const archiveBackend = nativeProcess;

/** Parse persisted control state once; optional advisory fields and older extra fields remain readable. */
export const readSolverRunState = (file: string): SolverRunState => {
  const raw = archiveBackend
    ? JSON.parse(archiveIO(file, () => archiveBackend.readRunArchive(file)))
    : readMathJson(file);
  const parsed = runState.safeParse(raw);
  if (!parsed.success) throw new Error(`math_resume_state_invalid:${parsed.error.issues[0]?.path.join('.')}`);
  return parsed.data as unknown as SolverRunState;
};
const writeRunCheckpoint = createMathJsonCheckpointWriter(
  archiveBackend && {
    matches: archiveBackend.runArchiveMatches,
    replace: (file, json) => archiveIO(file, () => archiveBackend.writeRunArchive(file, json)),
  },
);
export const writeSolverRunState = (file: string, state: SolverRunState): void => {
  const safeResearch = <T extends Pick<SolverRunState, 'lastFailure'>>(research: T): T =>
    research.lastFailure
      ? {
          ...research,
          lastFailure: { ...research.lastFailure, diagnostic: safeFailureDiagnostic(research.lastFailure.diagnostic) },
        }
      : research;
  writeRunCheckpoint(file, { ...safeResearch(state), workers: state.workers?.map(safeResearch) });
};
