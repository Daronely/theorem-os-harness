import type { WebFormalization, WebFormalizationRequest, WebResearchBudget } from '../formalizationTypes';
import type { WebRun } from '../shared';
import type { WebGuidanceInput } from '../collaboration';
import { webConversationLimits } from '../conversationTypes';
import type { ChatLibraryReference } from './chatReference';
import { webTaskEnvironment } from '../environment';

export type ChatDraftSettings = Required<
  Pick<
    WebFormalizationRequest,
    'providerId' | 'model' | 'environment' | 'effort' | 'maxRunSeconds' | 'maxTotalTokens' | 'research'
  >
> & {
  participation: 'guided' | 'automatic';
  research: WebResearchBudget;
  researchEffort?: WebFormalizationRequest['effort'];
  autoExplain?: boolean;
  explanationLanguage?: 'zh' | 'en';
};
export type ChatGuidanceDraft = {
  text: string;
  active: boolean;
  references?: ChatLibraryReference[];
  runId: string;
  taskRef?: { id: string; version: string };
};
export type ChatPendingMessage = { requestId: string; text: string };
export type ChatPendingGuidance = {
  runId: string;
  input: WebGuidanceInput;
  draft: { text: string; locale: 'zh' | 'en' };
};
export type ChatOriginalBackup = { text: string; settings?: ChatDraftSettings };
export type ChatDraft = {
  text: string;
  settings?: ChatDraftSettings;
  guidanceDraft?: ChatGuidanceDraft;
  pendingGuidance?: ChatPendingGuidance;
  pendingMessage?: ChatPendingMessage;
  references?: ChatLibraryReference[];
  originalBackup?: ChatOriginalBackup;
};
/** History and an uncertain POST retain their settings; a new original uses the shared mathematics environment. */
export function editableChatSettings(settings: ChatDraftSettings, preserve = false): ChatDraftSettings {
  return preserve || settings.environment === webTaskEnvironment
    ? settings
    : { ...settings, environment: webTaskEnvironment };
}
export function readEditedProblemId(parameters: URLSearchParams): string {
  const id = parameters.get('editProblem') ?? '';
  return /^[A-Za-z0-9_-]{1,128}$/u.test(id) ? id : '';
}

/** Old records may omit budgets; use the editable settings only for fields never recorded. */
export function historicalChatSettings(
  formalization: WebFormalization | undefined,
  run: WebRun | undefined,
  fallback: ChatDraftSettings,
): ChatDraftSettings {
  const research =
    formalization?.research ??
    (run
      ? { maxRunSeconds: run.maxRunSeconds, maxTotalTokens: run.maxTotalTokens ?? 0, maxTurns: run.maxTurns }
      : fallback.research);
  const effort =
    formalization?.effort ??
    (run && ['low', 'high', 'max'].includes(run.effort)
      ? (run.effort as ChatDraftSettings['effort'])
      : fallback.effort);
  const researchEffort =
    formalization?.researchEffort ??
    formalization?.effort ??
    (run && ['low', 'high', 'max'].includes(run.effort)
      ? (run.effort as ChatDraftSettings['effort'])
      : (fallback.researchEffort ?? fallback.effort));
  const autoExplain = formalization?.autoExplain ?? run?.autoExplain ?? fallback.autoExplain;
  const explanationLanguage =
    formalization?.explanationLanguage ?? run?.explanationLanguage ?? fallback.explanationLanguage;
  return {
    providerId: formalization?.providerId ?? run?.providerId ?? fallback.providerId,
    model: formalization?.model ?? run?.model ?? fallback.model,
    environment: formalization?.environment ?? run?.environment ?? fallback.environment,
    effort,
    ...(researchEffort !== effort ? { researchEffort } : {}),
    ...(autoExplain === undefined ? {} : { autoExplain }),
    ...(explanationLanguage ? { explanationLanguage } : {}),
    participation: formalization
      ? formalization.humanReview
        ? 'guided'
        : 'automatic'
      : run
        ? run.planApproval
          ? 'guided'
          : 'automatic'
        : fallback.participation,
    maxRunSeconds: formalization?.maxRunSeconds ?? fallback.maxRunSeconds,
    maxTotalTokens: formalization?.maxTotalTokens ?? fallback.maxTotalTokens,
    research: { ...research },
  };
}

export type ChatDraftPosition = { start: number; end: number; direction: 'forward' | 'backward' | 'none'; top: number };

type ChatDraftRuntime = {
  encode_chat_draft(draft: ChatDraft, questionLimit: number): string;
  decode_chat_draft(raw: string, questionLimit: number, onLegacyGuidance?: () => void): ChatDraft;
  save_chat_draft(
    scope: string,
    id: string,
    draft: ChatDraft,
    questionLimit: number,
    quotes: string[],
    editor?: string,
    position?: ChatDraftPosition,
  ): boolean;
  read_chat_draft(scope: string, id: string, questionLimit: number): ChatDraft | undefined;
  read_chat_draft_quotes(scope: string, id: string): string[];
  read_chat_draft_position(scope: string, editor: string): ChatDraftPosition | undefined;
  drop_chat_draft(scope: string, id: string): void;
  clear_chat_drafts(scope: string): void;
  migrate_legacy_chat_drafts(email: string, scope: string): void;
};
let runtime: ChatDraftRuntime | undefined;

export function setChatDraftRuntime(module: ChatDraftRuntime) {
  runtime = module;
}

export function encodeChatDraft(draft: ChatDraft): string {
  if (!runtime) throw new Error('Chat draft storage unavailable');
  return runtime.encode_chat_draft(draft, webConversationLimits.question);
}

export function decodeChatDraft(raw: string, onLegacyGuidance?: () => void): ChatDraft {
  return runtime?.decode_chat_draft(raw, webConversationLimits.question, onLegacyGuidance) ?? { text: raw };
}

export const chatDraftStorage = {
  save(scope: string, id: string, draft: ChatDraft, quotes: string[], editor?: string, position?: ChatDraftPosition) {
    return (
      runtime?.save_chat_draft(scope, id, draft, webConversationLimits.question, quotes, editor, position) ?? false
    );
  },
  read(scope: string, id: string) {
    return runtime?.read_chat_draft(scope, id, webConversationLimits.question);
  },
  quotes(scope: string, id: string) {
    return runtime?.read_chat_draft_quotes(scope, id) ?? [];
  },
  position(scope: string, editor: string) {
    return runtime?.read_chat_draft_position(scope, editor);
  },
  drop(scope: string, id: string) {
    runtime?.drop_chat_draft(scope, id);
  },
  clear(scope: string) {
    runtime?.clear_chat_drafts(scope);
  },
  migrateLegacy(email: string, scope: string) {
    runtime?.migrate_legacy_chat_drafts(email, scope);
  },
};
