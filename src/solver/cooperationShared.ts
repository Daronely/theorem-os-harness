import type { ProofCheck } from './modules/evidence';
import type { DeliveryRecord } from './deliveries';
import type { TaskProof } from './cooperativeProof';
import type { StatementReview } from './statementReview';
import type { DeliveryArtifactManifest } from './deliveryArtifacts';
import type { BlockerBasis, RouteBlocker, RetiredRoute } from './routeControl';
import type { PlanIssue } from './planDiagnostics';
import type { ProofRoute } from './proofRoutes';
import type { ObligationSnapshot, ObligationProgressReceipt } from './obligationProgress';
import type { mathematicalGaps } from './mathematicalGaps';
import type { NextCheckRecord } from './nextCheckContract';
import type { DeliveryReceipt } from './deliveryReceipts';
import type { ProofReadyRecord } from './proofReady';
import type { ProofImportRecord } from './proofImportRecord';
import type { ProofSearchRecord } from './proofSearchRecords';
import type { ResearchRecord } from './researchRecords';
import type { ResearchCheckpoint } from './researchCheckpoints';
import type { ContextCheckpointRejection } from './contextCheckpoint';
import type { HumanGuidanceRecord } from './humanGuidance';
import type { GoalProgressState } from './goalProgress';
import type { CooperativeTask, RouteRecord, TaskRecord } from './tasks';

export type ReviewRecord = {
  commit: string;
  sourceDigest: string;
  status: 'pending' | 'running' | 'accepted' | 'changes_requested';
  producerIds?: string[];
  independent?: boolean;
  workerId?: string;
  assignmentId?: string;
  summary?: string;
};
export type HumanEditRecord = {
  id: string;
  status: 'received' | 'applied' | 'rejected';
  reason?: string;
  receivedAt?: number;
  appliedAt?: number;
  baseVersion?: string;
  planVersion?: string;
  affectedTasks?: string[];
  pendingSync?: boolean;
  recheck?: {
    status: 'pending' | 'passed' | 'failed' | 'not-required' | 'superseded';
    tasks: {
      taskId: string;
      taskDigest: string;
      status: 'pending' | 'conditional' | 'passed' | 'failed' | 'removed' | 'superseded';
      reason?: string;
      lastCheck?: {
        commit: string;
        sourceDigest: string;
        environmentDigest: string;
        passed: boolean;
        conditional: boolean;
        receiptIds: string[];
      };
    }[];
  };
};
export type PlanPublication = {
  nonce: string;
  file: string;
  offset: number;
  eventDigest: string;
  baseVersion: string;
  planVersion: string;
  acceptedAt: number;
  finalized?: boolean;
};
export type InitialPlanPublication = PlanPublication;
export type PlanPublicationRejection = {
  nonce: string;
  file: string;
  offset: number;
  baseVersion: string;
  reason: string;
};
export type FailedTaskInput = {
  id: string;
  taskId: string;
  taskDigest: string;
  inputDigest: string;
  basis: BlockerBasis;
  declarationDigest?: string;
  attemptFingerprint?: string;
  relatedFailureIds?: string[];
  sourceDigest: string;
  targetDigest: string;
  seedSourceDigest: string;
  seedTargetDigest: string;
  canonicalSourceDigest: string;
  canonicalTargetDigest: string;
  feedback: string;
  repair?: { taskId: string; taskDigest: string; workerId: string; pending: boolean; startedAttempt?: number };
};
/** A Lead answer is bound to one immutable publication, not merely its producer task. */
export type ResearchDecision = {
  deliveryId: string;
  taskDigest?: string;
  findingDigest?: string;
  outcome: 'adopt' | 'source' | 'decline';
  reason: string;
  taskIds?: string[];
  sourcePaths?: string[];
  at: number;
  planVersion: string;
};

type InvalidTaskTransition = {
  taskId: string;
  from: TaskRecord['status'];
  to: TaskRecord['status'];
  cause:
    | 'dispatched'
    | 'interrupted'
    | 'reassigned'
    | 'reopened'
    | 'local-repair'
    | 'rejected'
    | 'input-blocked'
    | 'proof-checked'
    | 'research-completed'
    | 'integrated'
    | 'invalidated'
    | 'expired'
    | 'route-retired'
    | 'reconstructed';
  at: number;
};

export type CooperationState = {
  tasks: TaskRecord[];
  groups?: RouteRecord[];
  canonicalCommit?: string;
  leadSeedCommit?: string;
  review?: ReviewRecord;
  error?: string;
  /** Helpers recorded by the historical host adoption workflow. */
  landedHelpers?: {
    file: string;
    qualifiedName: string;
    commit: string;
    type: string;
    kind?: 'definition';
    producer?: string;
  }[];
  /** Context-only notes actually delivered to this worker; decisions remain separate from proof state. */
  humanGuidance?: HumanGuidanceRecord[];
  /** Scoped advisory history, derived from immutable delivery records. */
  mathematicalGaps?: ReturnType<typeof mathematicalGaps>;
  /** Durable scoped investigations and explicit Lead decisions; all outcomes remain advisory. */
  nextChecks?: NextCheckRecord[];
  history?: {
    task: CooperativeTask;
    producer?: string;
    proof?: TaskProof;
    integratedCheck?: ProofCheck;
    finding?: string;
    researchCompletion?: ResearchRecord;
  }[];
  deliveries?: DeliveryRecord[];
  cursors?: Record<string, number>;
  edits?: HumanEditRecord[];
  researchDecisions?: ResearchDecision[];
  deliveryReceipts?: DeliveryReceipt[];
  proofReadyRecords?: ProofReadyRecord[];
  proofImports?: ProofImportRecord[];
  /** Latest host-retained search checkpoint per task; advisory and independently revalidated on use. */
  proofSearchRecords?: Record<string, ProofSearchRecord>;
  planVersion?: string;
  planEdited?: boolean;
  statementReviews?: StatementReview[];
  initialPlanPublication?: InitialPlanPublication;
  /** Last immutable live publication; its dispatch continuation is process-local. */
  planPublication?: PlanPublication;
  /** Latest unresolved live intake error; it does not reject the accepted graph or change scheduling. */
  planPublicationRejection?: PlanPublicationRejection;
  /** Worker-private projection of the current checkpoint request's diagnostic. */
  contextCheckpointRejection?: ContextCheckpointRejection;
  planRejection?: {
    proposalDigest: string;
    inputDigest: string;
    error: string;
    stalled: boolean;
    malformed?: true;
    issues?: PlanIssue[];
  };
  lastLeadInputDigest?: string;
  /** Durable Lead wake-ups; a restart re-asks those whose dispatch did not settle. */
  leadWakes?: import('./leadWakes').LeadWakes;
  /** Status changes their named cause does not admit; recorded for diagnosis, never repaired. */
  invalidTaskTransitions?: InvalidTaskTransition[];
  /** A saved unfinished Lead turn waits for changed inputs; it is not a completed decision. */
  lastLeadPauseInputDigest?: string;
  /** Human approval of the first accepted plan, when the run requires it (state.planApproval). */
  planApproval?: import('./planApproval').PlanApprovalRecord;
  /**
   * Last wake for peers left without work while others run. Per-peer episodes retain unanswered counts and retry
   * times for each continuous idle wait; aggregate count/workerIds also support older saved states.
   */
  idlePeerWake?: import('./leadInbox').IdlePeerWake;
  /** Inbox basis time of the last Lead turn that decided (accepted or published a plan); undecided turns leave it. */
  leadDecisionBasisAt?: number;
  /**
   * Latest original-goal path stall (no runnable frontier input). `answeredAt` once a Lead turn shown it adopted or declined
   * every presented input, or the stall changed; after MAX_UNANSWERED_GOAL_PATH_TURNS turns that did neither, it is
   * recorded as `ignoredAt` instead. `declined` keeps the Lead's reasons for this stall.
   */
  goalPathStall?: {
    digest: string;
    active: boolean;
    at: number;
    goalIds: string[];
    taskIds: string[];
    answeredAt?: number;
    unanswered?: number;
    ignoredAt?: number;
    declined?: { taskId: string; reason: string; at: number }[];
  };
  /** Host observation of started worker time without new checked inputs on each frozen goal's path. */
  goalProgress?: GoalProgressState;
  /** Durable mathematical input/method tombstones, independent of scheduling and plan revisions. */
  capacityExplorationInputs?: {
    inputDigest: string;
    focus: import('./capacityExploration').CapacityExplorationFocus;
    targetTaskId: string;
    taskId: string;
  }[];
  failedTaskInputs?: FailedTaskInput[];
  blockers?: RouteBlocker[];
  retiredRoutes?: RetiredRoute[];
  /** Branch-exclusive members are kept by task ID after their proof route leaves the graph. */
  retiredRouteTasks?: Record<string, string>;
  proofRoutes?: ProofRoute[];
  progressSnapshot?: ObligationSnapshot;
  progressReceipts?: ObligationProgressReceipt[];
  unchangedResearch?: Record<string, { taskDigest: string; notesBlob: string; count: number }>;
  researchCheckpoints?: Record<string, ResearchCheckpoint>;
  researchDrafts?: Record<
    string,
    {
      taskDigest: string;
      workerId: string;
      assignmentId?: string;
      seedCommit: string;
      canonicalCommit?: string;
      commit: string;
      outputDigest: string;
      artifacts: DeliveryArtifactManifest;
      suspended?: boolean;
      feasibilityInputDigest?: string;
      /** Exact saved notes already attributed to this task; retaining inherited bytes cannot create this marker. */
      handoffNotesDigest?: string;
    }
  >;
  recheck?: { canonicalCommit: string; total: number; completed: number; taskId?: string };
  initialPlanFallback?: { at: number; reason: string };
  /** What the last started Lead turn saw. */
  leadInboxBasis?: import('./leadInbox').LeadInboxBasis;
};
