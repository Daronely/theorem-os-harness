import fs from 'node:fs/promises';
import { setTaskDraftRuntime } from '../../apps/web/client/draft';
import { setDraftRecoveryRuntime } from '../../apps/web/client/draftRecovery';
import { setOwnedDraftsRuntime } from '../../apps/web/client/ownedDrafts';
import { setChatAnswerRuntime } from '../../apps/web/client/chatAnswer';
import { setChatArtifactRuntime } from '../../apps/web/client/chatArtifactNavigation';
import { setChatMathematicsRuntime } from '../../apps/web/client/chatMathematics';
import { setChatReadingPositionRuntime } from '../../apps/web/client/chatReadingPosition';
import { setChatConversationRuntime } from '../../apps/web/client/chatConversations';
import { setChatHistoryRuntime } from '../../apps/web/client/chatHistory';
import { setPlanDecisionSummaryRuntime } from '../../apps/web/client/decisionSummaryModel';
import { setGuidanceOutcomeRuntime } from '../../apps/web/client/guidanceOutcomeModel';
import { setFirstResearchBudgetRuntime } from '../../apps/web/client/firstResearchBudgetValidation';
import { setProblemDraftLifecycleRuntime } from '../../apps/web/client/problemDraftLifecycle';
import { setPersonalApprovalRuntime } from '../../apps/web/client/personalApprovalStore';
import { setResearchOverviewRuntime } from '../../apps/web/client/researchOverviewModel';
import { setResearchDiscussionRuntime } from '../../apps/web/client/researchDiscussionDraft';
import { setResearchDraftStoreRuntime } from '../../apps/web/client/researchDraftStore';
import { setResearchTransportRuntime } from '../../apps/web/client/researchTransport';
import { setRunSnapshotRuntime } from '../../apps/web/client/runSnapshot';
import { setChatDraftRuntime } from '../../apps/web/client/chatDraft';
import { setChatReferenceRuntime } from '../../apps/web/client/chatReference';
import { setSubmissionIdentityRuntime } from '../../apps/web/client/submissionIdentity';
import { setTrajectoryRuntime } from '../../apps/web/client/trajectory';

type Runtime = Parameters<typeof setTaskDraftRuntime>[0] &
  Parameters<typeof setDraftRecoveryRuntime>[0] &
  Parameters<typeof setOwnedDraftsRuntime>[0] &
  Parameters<typeof setChatAnswerRuntime>[0] &
  Parameters<typeof setChatArtifactRuntime>[0] &
  Parameters<typeof setChatMathematicsRuntime>[0] &
  Parameters<typeof setChatReadingPositionRuntime>[0] &
  Parameters<typeof setChatConversationRuntime>[0] &
  Parameters<typeof setChatHistoryRuntime>[0] &
  Parameters<typeof setPlanDecisionSummaryRuntime>[0] &
  Parameters<typeof setGuidanceOutcomeRuntime>[0] &
  Parameters<typeof setFirstResearchBudgetRuntime>[0] &
  Parameters<typeof setProblemDraftLifecycleRuntime>[0] &
  Parameters<typeof setPersonalApprovalRuntime>[0] &
  Parameters<typeof setResearchOverviewRuntime>[0] &
  Parameters<typeof setResearchDiscussionRuntime>[0] &
  Parameters<typeof setResearchDraftStoreRuntime>[0] &
  Parameters<typeof setResearchTransportRuntime>[0] &
  Parameters<typeof setRunSnapshotRuntime>[0] &
  Parameters<typeof setChatDraftRuntime>[0] &
  Parameters<typeof setChatReferenceRuntime>[0] &
  Parameters<typeof setSubmissionIdentityRuntime>[0] &
  Parameters<typeof setTrajectoryRuntime>[0] & {
    initSync(options: { module: Uint8Array }): void;
    estimate_research_amounts(tokens: Float64Array, rate: number): Float64Array | undefined;
    parse_research_rate(raw: string): number | undefined;
  };

const glue = new URL('../../out/web/browser/workbench.js', import.meta.url);
const wasm = await fs.readFile(new URL('workbench_bg.wasm', glue)).catch(() => {
  throw new Error('Run bun run build:web before running the workbench draft tests.');
});
export const workbenchRuntime: Runtime = await import(/* @vite-ignore */ glue.href);
const runtime = workbenchRuntime;
runtime.initSync({ module: wasm });
setTaskDraftRuntime(runtime);
setDraftRecoveryRuntime(runtime);
setOwnedDraftsRuntime(runtime);
setChatAnswerRuntime(runtime);
setChatArtifactRuntime(runtime);
setChatMathematicsRuntime(runtime);
setChatReadingPositionRuntime(runtime);
setChatConversationRuntime(runtime);
setChatHistoryRuntime(runtime);
setPlanDecisionSummaryRuntime(runtime);
setGuidanceOutcomeRuntime(runtime);
setFirstResearchBudgetRuntime(runtime);
setProblemDraftLifecycleRuntime(runtime);
setPersonalApprovalRuntime(runtime);
setResearchOverviewRuntime(runtime);
setResearchDiscussionRuntime(runtime);
setResearchDraftStoreRuntime(runtime);
setResearchTransportRuntime(runtime);
setRunSnapshotRuntime(runtime);
setChatDraftRuntime(runtime);
setChatReferenceRuntime(runtime);
setSubmissionIdentityRuntime(runtime);
setTrajectoryRuntime(runtime);
