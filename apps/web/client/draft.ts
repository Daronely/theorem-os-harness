import type { WebContinuation, WebCoordination, WebEffort, WebEnvironment } from '../shared';
import type { ResearchModulePlan } from '../../../src/solver/modules/policy';
import { localizeMessage, t } from '../i18n';
import type { ClassicOrigin } from './classicPreparation';
import type { ResearchLibraryProposalOrigin } from '../researchLibraryProposalOrigin';

export const taskDraftSchema = 'theorem-os.web-draft.v1';
export const taskDraftStorageKey = 'theorem-os.web-draft.v1';

export type TaskDraft = {
  providerId: string;
  model: string;
  source: string;
  task: string;
  maxTurns: string;
  maxRunSeconds: string;
  /** In units of 10,000 tokens. Empty means no token cap. Older drafts omit it. */
  maxTotalTokens?: string;
  workers: string;
  effort: WebEffort;
  environment: WebEnvironment;
  autoExplain?: boolean;
  explanationLanguage?: 'zh' | 'en';
  coordination: WebCoordination;
  researchMode?: 'legacy' | 'skill';
  skillLoading?: 'native' | 'file';
  nativeTeamCapacity?: number;
  nativeTeamPreferredProfiles?: string[];
  /** Hold proof work until the initial route is approved. Only `true` is stored. */
  planApproval?: true;
  templateId: string;
  modulePlan?: ResearchModulePlan;
  knowledgeDigest?: string | null;
  /** A version of one of this account's runs to start from; archives never carry one, it names a run of their owner. */
  continueFrom?: WebContinuation;
  formalization?: { id: string; evidenceSha256: string };
  problemBudget?: { runId: string; projectId?: string };
  /** Recipient-owned reading reference, never the author's private run or the share capability. */
  sharedProofOrigin?: { readingId: string; title: string; digest: string };
  classicOrigin?: ClassicOrigin;
  libraryProposalOrigin?: ResearchLibraryProposalOrigin;
};

type FileInput = Pick<File, 'name' | 'size' | 'arrayBuffer'>;
type TaskDraftRuntime = {
  editable_task_draft(draft: TaskDraft, unresolved: boolean, fixedEnvironment?: WebEnvironment): TaskDraft;
  encode_task_draft(draft: TaskDraft): string;
  decode_task_draft(value: unknown): TaskDraft;
  read_task_draft_file(file: FileInput): Promise<TaskDraft>;
};
let runtime: TaskDraftRuntime | undefined;

export function setTaskDraftRuntime(module: TaskDraftRuntime) {
  runtime = module;
}

function native(): TaskDraftRuntime {
  if (!runtime) throw new Error(t('草稿保存不可用'));
  return runtime;
}

export function editableTaskDraft(draft: TaskDraft, unresolved = false, fixedEnvironment?: WebEnvironment): TaskDraft {
  return native().editable_task_draft(draft, unresolved, fixedEnvironment);
}

export function encodeTaskDraft(draft: TaskDraft): string {
  try {
    return native().encode_task_draft(draft);
  } catch {
    throw new Error(t('任务草稿格式无效'));
  }
}

export function decodeTaskDraft(value: unknown): TaskDraft {
  try {
    return native().decode_task_draft(value);
  } catch {
    throw new Error(t('任务草稿格式无效'));
  }
}

export async function readTaskDraftFile(file: FileInput): Promise<TaskDraft> {
  try {
    return await native().read_task_draft_file(file);
  } catch (error) {
    throw new Error(error instanceof Error ? localizeMessage(error.message) : t('任务草稿格式无效'));
  }
}
