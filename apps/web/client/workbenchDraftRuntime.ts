import { setResearchBriefRuntime } from './researchBriefPreview';
import { setWorkspaceRecordsRuntime } from './workspaceRecords';
import { setWorkspaceUsageRuntime } from './workspaceUsage';
import { setWorkspaceSearchRuntime } from './workspaceSearch';
import { setCollaborationInboxRuntime } from './collaborationInbox';
import { setBackgroundReviewRuntime } from './backgroundReview';
import type { TaskDraft } from './draft';
import type { WebSession } from '../shared';
import type { ResearchReleaseRef } from '../researchAssetTypes';
import type { ResearchSelection } from './researchSelection';
import { setTaskDraftRuntime } from './draft';
import { setDraftRecoveryRuntime, type ReplacementReason } from './draftRecovery';
import { setOwnedDraftsRuntime } from './ownedDrafts';
import { setChatAnswerRuntime } from './chatAnswer';
import { setChatArtifactRuntime } from './chatArtifactNavigation';
import { setChatComposerInputRuntime } from './chatComposerInput';
import { setChatMathematicsRuntime } from './chatMathematics';
import { setChatProofStatusRuntime } from './chatProofStatus';
import { setChatReadingPositionRuntime } from './chatReadingPosition';
import { setChatConversationRuntime } from './chatConversations';
import { setChatHistoryRuntime } from './chatHistory';
import { setChatHistoryViewRuntime } from './chatHistoryView';
import { setChatOriginalRuntime } from './chatOriginal';
import { setProblemDraftLifecycleRuntime } from './problemDraftLifecycle';
import { setPersonalApprovalRuntime } from './personalApprovalStore';
import { setResearchDiscussionRuntime } from './researchDiscussionDraft';
import { setResearchDraftStoreRuntime } from './researchDraftStore';
import { setResearchTransportRuntime } from './researchTransport';
import { setRunSnapshotRuntime } from './runSnapshot';
import { setChatDraftRuntime } from './chatDraft';
import { setChatReferenceRuntime } from './chatReference';
import { setSubmissionIdentityRuntime } from './submissionIdentity';
import { setChatGuidanceReceiptRuntime } from './ui/ChatGuidanceReceipt';
import { setChatMessageRuntime } from './ui/ChatMessageContent';
import { setChatPlanDecisionRuntime } from './ui/ChatPlanDecision';
import { setChatStatementDecisionRuntime } from './ui/ChatStatementDecision';
import { setChatThreadRuntime } from './ui/ChatWorkspace';
import { setPlanDecisionSummaryRuntime } from './decisionSummaryModel';
import { setGuidanceOutcomeRuntime } from './guidanceOutcomeModel';
import { setFirstResearchBudgetRuntime } from './firstResearchBudgetValidation';
import { setFirstResearchStartRuntime } from './ui/FirstResearchStart';
import { setResearchStartCostRuntime } from './researchStartCost';
import { setResearchOverviewRuntime } from './researchOverviewModel';
import { setResearchOverviewViewRuntime } from './researchOverview';
import { loadLeanSource } from './sourceText';

type DraftStorage = Pick<Storage, 'getItem' | 'setItem' | 'removeItem'>;
export type DraftAutosave = {
  ready: boolean;
  changed(): void;
  save(): void;
  restore(apply: (draft: TaskDraft) => void): boolean;
  reset(): void;
};
export type WorkbenchTaskImport = { update(): void; reset(): void };
export type WorkbenchDraftRecovery = {
  update(submitting: boolean): void;
  load(): void;
  remember(before: TaskDraft, after: TaskDraft, reason: ReplacementReason, libraries?: ResearchReleaseRef[]): void;
  clear(): void;
};
type DraftRecoveryState = {
  owner?: string;
  revision: number;
  selectedId: string;
  composing: boolean;
  submitting: boolean;
  libraries: ResearchReleaseRef[];
  unresolved: boolean;
};
type PrepareResearchSelection = ResearchSelection['prepare'];
type TaskImportState = {
  revision: number;
  submitting: boolean;
  session?: WebSession;
  unresolved: boolean;
};
export type DraftRuntime = Parameters<typeof setResearchBriefRuntime>[0] &
  Parameters<typeof setWorkspaceRecordsRuntime>[0] &
  Parameters<typeof setWorkspaceUsageRuntime>[0] &
  Parameters<typeof setWorkspaceSearchRuntime>[0] &
  Parameters<typeof setCollaborationInboxRuntime>[0] &
  Parameters<typeof setTaskDraftRuntime>[0] &
  Parameters<typeof setDraftRecoveryRuntime>[0] &
  Parameters<typeof setOwnedDraftsRuntime>[0] &
  Parameters<typeof setChatAnswerRuntime>[0] &
  Parameters<typeof setChatArtifactRuntime>[0] &
  Parameters<typeof setChatComposerInputRuntime>[0] &
  Parameters<typeof setChatMathematicsRuntime>[0] &
  Parameters<typeof setChatProofStatusRuntime>[0] &
  Parameters<typeof setChatReadingPositionRuntime>[0] &
  Parameters<typeof setChatConversationRuntime>[0] &
  Parameters<typeof setChatHistoryRuntime>[0] &
  Parameters<typeof setChatHistoryViewRuntime>[0] &
  Parameters<typeof setChatOriginalRuntime>[0] &
  Parameters<typeof setChatGuidanceReceiptRuntime>[0] &
  Parameters<typeof setChatMessageRuntime>[0] &
  Parameters<typeof setChatPlanDecisionRuntime>[0] &
  Parameters<typeof setPlanDecisionSummaryRuntime>[0] &
  Parameters<typeof setGuidanceOutcomeRuntime>[0] &
  Parameters<typeof setFirstResearchBudgetRuntime>[0] &
  Parameters<typeof setFirstResearchStartRuntime>[0] &
  Parameters<typeof setResearchStartCostRuntime>[0] &
  Parameters<typeof setResearchOverviewRuntime>[0] &
  Parameters<typeof setResearchOverviewViewRuntime>[0] &
  Parameters<typeof setChatStatementDecisionRuntime>[0] &
  Parameters<typeof setChatThreadRuntime>[0] &
  Parameters<typeof setProblemDraftLifecycleRuntime>[0] &
  Parameters<typeof setPersonalApprovalRuntime>[0] &
  Parameters<typeof setResearchDiscussionRuntime>[0] &
  Parameters<typeof setResearchDraftStoreRuntime>[0] &
  Parameters<typeof setResearchTransportRuntime>[0] &
  Parameters<typeof setRunSnapshotRuntime>[0] &
  Parameters<typeof setChatDraftRuntime>[0] &
  Parameters<typeof setChatReferenceRuntime>[0] &
  Parameters<typeof setSubmissionIdentityRuntime>[0] & {
    WorkbenchDraftRecovery: new (
      panel: HTMLElement,
      english: boolean,
      storage: () => DraftStorage,
      state: () => DraftRecoveryState,
      prepare: PrepareResearchSelection,
      apply: (
        draft: TaskDraft,
        selected: Awaited<ReturnType<PrepareResearchSelection>> | undefined,
        restoreLibraries: boolean,
        fromSettings: boolean,
      ) => void,
      notify: (message: string) => void,
      focus: () => void,
    ) => WorkbenchDraftRecovery;
    WorkbenchTaskImport: new (
      dialog: HTMLDialogElement,
      english: boolean,
      state: () => TaskImportState,
      show: (dialog: HTMLDialogElement) => void,
      apply: (draft: TaskDraft) => void,
      notify: (message: string) => void,
    ) => WorkbenchTaskImport;
    DraftAutosave: new (
      storage: DraftStorage,
      capture: () => TaskDraft,
      translate: typeof import('../i18n').t,
      status: HTMLElement,
    ) => DraftAutosave;
  };

export async function loadWorkbenchDrafts() {
  const runtime = await loadLeanSource();
  if (!runtime) return;
  setCollaborationInboxRuntime(runtime);
  setWorkspaceSearchRuntime(runtime);
  setWorkspaceRecordsRuntime(runtime);
  setResearchBriefRuntime(runtime);
  setWorkspaceUsageRuntime(runtime);
  setTaskDraftRuntime(runtime);
  setBackgroundReviewRuntime(runtime);
  setDraftRecoveryRuntime(runtime);
  setOwnedDraftsRuntime(runtime);
  setChatAnswerRuntime(runtime);
  setChatArtifactRuntime(runtime);
  setChatComposerInputRuntime(runtime);
  setChatMathematicsRuntime(runtime);
  setChatProofStatusRuntime(runtime);
  setChatReadingPositionRuntime(runtime);
  setChatConversationRuntime(runtime);
  setChatHistoryRuntime(runtime);
  setChatHistoryViewRuntime(runtime);
  setChatOriginalRuntime(runtime);
  setChatGuidanceReceiptRuntime(runtime);
  setChatMessageRuntime(runtime);
  setChatPlanDecisionRuntime(runtime);
  setPlanDecisionSummaryRuntime(runtime);
  setGuidanceOutcomeRuntime(runtime);
  setFirstResearchBudgetRuntime(runtime);
  setFirstResearchStartRuntime(runtime);
  setResearchStartCostRuntime(runtime);
  setResearchOverviewRuntime(runtime);
  setResearchOverviewViewRuntime(runtime);
  setChatStatementDecisionRuntime(runtime);
  setChatThreadRuntime(runtime);
  setProblemDraftLifecycleRuntime(runtime);
  setPersonalApprovalRuntime(runtime);
  setResearchDiscussionRuntime(runtime);
  setResearchDraftStoreRuntime(runtime);
  setResearchTransportRuntime(runtime);
  setRunSnapshotRuntime(runtime);
  setChatDraftRuntime(runtime);
  setChatReferenceRuntime(runtime);
  setSubmissionIdentityRuntime(runtime);
  return runtime;
}
