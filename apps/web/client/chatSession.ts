import type {
  WebConversation,
  WebConversationMessage,
  WebConversationRequest,
  WebConversationSummary,
} from '../conversationTypes';
import {
  webFormalizationDefaults,
  webFormalizationLimits,
  type WebFormalization,
  type WebFormalizationCapabilities,
} from '../formalizationTypes';
import type { WebRun, WebSavedKey, WebSession } from '../shared';
import { locale, localizeMessage, t } from '../i18n';
import { researchExamples } from '../problemExamples';
import { webTaskEnvironment } from '../environment';
import {
  renderChatComposer,
  renderChatHistory,
  renderChatOriginal,
  renderChatThread,
  type ChatBudgets,
  type ChatProvider,
} from './ui/ChatWorkspace';
import { ChatReadingPosition } from './chatReadingPosition';
import type { AgentActivity } from './agentActivity';
import type { FormalizationActivityStore } from './formalizationActivityStore';
import { buildSolveProcess, type SolveProcess } from './solveProcess';
import { quoteThinkingStep, type ThinkingStep } from './thinkingProcess';
import { nextSteps, summarizeGoals } from '../report';
import type { ChatArtifactKind } from './chatArtifactNavigation';
import { clockTime } from './collaborationUi';
import type { PlanApprovalProps } from './ui/RunHeader';
import {
  decodeChatDraft,
  editableChatSettings,
  encodeChatDraft,
  historicalChatSettings,
  readEditedProblemId,
  type ChatDraft,
  type ChatDraftSettings,
  type ChatGuidanceDraft,
  type ChatPendingGuidance,
  type ChatPendingMessage,
  type ChatOriginalBackup,
} from './chatDraft';
import { libraryReferenceId, withLibraryReferences, type ChatLibraryReference } from './chatReference';
import type { ProblemDraftValue } from '../problemDraftTypes';
import type { ProblemDraftPanelProps } from './problemDrafts';
import {
  captureProblemDraftSubmission,
  completeProblemDraftSubmission,
  resetProblemDraftBinding,
} from './problemDraftLifecycle';
import { SubmissionIdentity } from './submissionIdentity';
import { automaticExplanationSettings } from './automaticExplanation';
import { retainLatestRun } from './runSnapshot';
import { statementTemplate } from './productFlow';
import { loadRunGuidanceFeedback } from './runGuidanceFeedback';
import type { ResearchFeedback } from '../researchProjectTypes';
import { backgroundReviewPending } from './backgroundReview';
import { ChatAnswers } from './chatAnswer';
import { chatMathematics } from './chatMathematics';
import { detailLevel } from './detailLevel';
import { forgetKey, ownedTabKeyStorage, rememberedKey, rememberKey } from './keyMemory';

const running = (item?: { status: string }) => item?.status === 'queued' || item?.status === 'running';
const reason = (error: unknown) => localizeMessage(error instanceof Error ? error.message : String(error));
type TaskLinks = Pick<WebConversation, 'runId' | 'formalizationId' | 'followFormalization'>;
const sameTaskLinks = (left?: TaskLinks, right?: TaskLinks) =>
  left?.runId === right?.runId &&
  left?.formalizationId === right?.formalizationId &&
  left?.followFormalization === right?.followFormalization;
type ReadOptions = RequestInit & { firstResponseTimeoutMs?: number };
type Request = {
  <T>(url: string, init?: ReadOptions): Promise<T>;
  <T>(url: string, init: ReadOptions, etag: (value: string | null) => void): Promise<T | undefined>;
};
type DraftPosition = { start: number; end: number; direction: 'forward' | 'backward' | 'none'; top: number };
type ConversationSnapshot = { conversation: WebConversation; etag: string | null };
type Options = {
  request: Request;
  draftScope: string;
  keyRequired(providerId: string): boolean;
  session(): WebSession | undefined;
  runs(): readonly WebRun[];
  onOpenRun(id: string): void;
  connected(): boolean;
  onSelection(run?: WebRun): void;
  /** A conversation was opened or replaced; one without a run still names the page. */
  onConversation(): void;
  /** `attached` names the conversation of a run already on screen, which the reader may still be browsing to from the history. */
  onNavigate(id: string, mode: 'push' | 'replace', attached?: boolean, editedProblem?: string): void;
  onArtifact(kind: ChatArtifactKind, target?: { taskId?: string; messageId?: string }, auto?: boolean): void;
  onShare(run: WebRun): void;
  onRecover(run: WebRun, action: string, button: HTMLButtonElement): void;
  onKeysChanged(keys: WebSavedKey[]): void;
  onSample(): void;
  onHistory(): void;
  /** What the formalization and the Agents of this conversation did; both are owner-only reads, so a sample run has none. */
  agentActivity: AgentActivity;
  formalizationActivity: FormalizationActivityStore;
  onLean(): void;
  onGuidance(run: WebRun): void;
  planApproval(run: WebRun): PlanApprovalProps | undefined;
  onApprovePlan(run: WebRun): void;
  onPlan(run: WebRun, edit: boolean): void;
  onCancelRun(run: WebRun): void;
  isSample(run: WebRun): boolean;
  problemDraftTarget?(): ProblemDraftPanelProps['target'];
  onRestoreProblemDraft?: ProblemDraftPanelProps['onRestore'];
};

/** Owns the conversation and its draft. Proof tasks remain independent server jobs. */
export class ChatSession {
  private conversation?: WebConversation;
  // Only the current tab keeps recent messages. Actions use the conversation confirmed by the server.
  private readonly recentConversations = new Map<string, ConversationSnapshot>();
  private summaries: WebConversationSummary[] = [];
  private historyLoaded = false;
  private historyFailed = false;
  private historyRevision = 0;
  private run?: WebRun;
  private formalization?: WebFormalization;
  private capabilities?: WebFormalizationCapabilities;
  private formalizations: WebFormalization[] = [];
  private capabilitiesRevision = 0;
  private draft = '';
  private references: ChatLibraryReference[] = [];
  private editedProblem = readEditedProblemId(new URLSearchParams(location.search));
  private originalBackup?: ChatOriginalBackup;
  private environment: 'standard' | 'mathlib' = 'mathlib';
  private effort: 'low' | 'high' | 'max' = 'high';
  private researchEffort: 'low' | 'high' | 'max' = 'high';
  private autoExplain: ChatDraftSettings['autoExplain'] = true;
  private explanationLanguage: ChatDraftSettings['explanationLanguage'] = locale;
  private participation: 'guided' | 'automatic' = 'automatic';
  private apiKey = '';
  private keyBusy = false;
  private keyNotice = '';
  private providerId = '';
  private model = '';
  private budgets: ChatBudgets = structuredClone(webFormalizationDefaults);
  private hasDraftSettings = false;
  private connection?: { status: 'available' | 'unknown' | 'error'; message: string };
  private checkingConnection = false;
  private connectionRevision = 0;
  private startingResearch = false;
  private loading = false;
  private submitting = false;
  private error = '';
  // A failed read shows until a later read succeeds; a failed send, stop or guidance keeps `error` until the next action.
  private readError = '';
  private taskReadError = '';
  private threadRetryAt = 0;
  private guidanceDraft?: ChatGuidanceDraft;
  private pendingGuidance?: ChatPendingGuidance;
  private guidanceErrorId = '';
  private pendingMessage?: ChatPendingMessage;
  private messageErrorId = '';
  private generation = 0;
  private threadReads = new AbortController();
  private ownerRevision = 0;
  private readRevision = 0;
  private timer?: ReturnType<typeof setTimeout>;
  private refreshing = false;
  private taskRead?: { links: TaskLinks; revision: number; controller: AbortController; pending: Promise<void> };
  private listRead?: Promise<unknown>;
  private lastTaskRefresh = 0;
  private lastListRefresh = 0;
  private attachRunId = '';
  private seed?: WebFormalization;
  private currentId = new URLSearchParams(location.search).get('chat') ?? '';
  private readonly drafts = new Map<string, ChatDraft>();
  private readonly unsavedDrafts = new Set<string>();
  private readonly submissionIdentity: SubmissionIdentity;
  private readonly quotedDrafts = new Map<string, string[]>();
  private readonly draftPositions = new Map<string, DraftPosition>();
  private renderedDraftId?: string;
  private readonly thread = document.querySelector<HTMLElement>('#research-chat-thread')!;
  private readonly composer = document.querySelector<HTMLElement>('#natural-research')!;
  private readonly list = document.querySelector<HTMLElement>('#chat-history-list')!;
  private readonly originalPanel = document.querySelector<HTMLElement>('#chat-original-panel')!;
  private readonly livePanel = document.querySelector<HTMLElement>('#chat-live-panel')!;
  private liveRenderer?: typeof import('./ui/LiveWorkspace').renderLiveWorkspace;
  private liveLoading?: Promise<void>;
  private readonly reading: ChatReadingPosition;
  /** Detailed reading can open the workspace automatically on a wide screen. */
  private readonly wide = matchMedia('(min-width: 1101px)');
  /** The tasks whose live workspace opened by itself, so a redraw does not reopen one the reader closed. */
  private readonly liveShown = new Set<string>();
  /** The check the reader picked in each task's live workspace; without one it follows the latest. */
  private readonly liveSelected = new Map<string, string>();
  private solveCache?: { key: string; process: SolveProcess };
  private liveFrame = false;
  private lastActionPoll = 0;
  private guidanceFeedback = { runId: '', records: [] as ResearchFeedback[], loading: false, error: '', readAt: 0 };
  private readonly answers: ChatAnswers;
  private lastAnswerRefresh = 0;

  constructor(private readonly options: Options) {
    this.answers = new ChatAnswers(options.request, locale, () => {
      this.redraw();
      this.schedule();
    });
    this.submissionIdentity = new SubmissionIdentity(
      {
        getItem: key => (options.draftScope ? sessionStorage.getItem(`${key}.${options.draftScope}`) : null),
        setItem: (key, value) => {
          if (options.draftScope) sessionStorage.setItem(`${key}.${options.draftScope}`, value);
        },
        removeItem: key => {
          if (options.draftScope) sessionStorage.removeItem(`${key}.${options.draftScope}`);
        },
      },
      'theorem-os.chat-submission.v1',
    );
    this.reading = new ChatReadingPosition(
      this.thread,
      document.querySelector<HTMLButtonElement>('[data-chat-latest]')!,
      options.draftScope,
    );
    this.reading.select(this.currentId);
    this.draft = this.restoredDraft(this.draftId);
    this.draw();
    // A read of what the task did redraws the process where it stands; it never starts one by itself.
    options.agentActivity.subscribe(id => {
      if (id === this.run?.id) this.redraw();
    });
    options.formalizationActivity.subscribe(id => {
      if (id === (this.formalization ?? this.seed)?.id) this.redraw();
    });
    this.wide.addEventListener('change', () => this.draw());
    document.addEventListener('visibilitychange', () => {
      if (document.hidden) this.schedule();
      else void this.refresh();
    });
    window.addEventListener('offline', () => clearTimeout(this.timer));
    window.addEventListener('pagehide', () => {
      this.rememberDraft();
      this.apiKey = '';
      clearTimeout(this.timer);
      this.clearRecentConversations();
    });
    window.addEventListener('beforeunload', event => {
      if (
        ![...this.unsavedDrafts].some(id => {
          const draft = this.drafts.get(id);
          return (
            draft?.text.trim() ||
            draft?.guidanceDraft?.text.trim() ||
            draft?.originalBackup?.text.trim() ||
            draft?.pendingGuidance
          );
        })
      )
        return;
      event.preventDefault();
      event.returnValue = '';
    });
  }
  get id() {
    return this.currentId;
  }
  get runId() {
    return this.formalization?.runId ?? this.conversation?.runId ?? this.run?.id;
  }
  get selected() {
    return this.conversation;
  }
  updateOverview() {
    if (!this.conversation && !this.run) this.draw();
  }
  get editingProblem() {
    return this.editedProblem;
  }
  private get draftId() {
    return this.currentId || (this.editedProblem ? `edit-${this.editedProblem}` : 'home');
  }
  private get activeGuidance() {
    return this.guidanceDraft?.active ? this.guidanceDraft : undefined;
  }
  private get editorDraftId() {
    return this.activeGuidance ? `${this.draftId}.guidance` : this.draftId;
  }
  private get editorText() {
    return this.activeGuidance?.text ?? this.draft;
  }
  private get awaitingDiscussionModel() {
    return Boolean(this.taskRead || this.taskReadError) && !this.run && !this.formalization;
  }
  clearRecentConversations() {
    this.recentConversations.clear();
  }
  /** An empty scope revokes the current owner while the workbench reconnects. */
  bindOwner(scope: string) {
    if (scope === this.options.draftScope) return;
    const previous = this.options.draftScope;
    this.ownerRevision++;
    this.readRevision++;
    this.historyRevision++;
    this.capabilitiesRevision++;
    this.clearRecentConversations();
    this.answers.clear();
    this.lastAnswerRefresh = 0;
    this.listRead = undefined;
    clearTimeout(this.timer);
    this.refreshing = false;
    this.home(true, false);
    this.drafts.clear();
    this.unsavedDrafts.clear();
    this.quotedDrafts.clear();
    this.draftPositions.clear();
    this.renderedDraftId = undefined;
    this.options.draftScope = scope;
    this.reading.bind(scope);
    try {
      for (const key of Object.keys(sessionStorage)) {
        if (
          key.startsWith(`theorem-os.chat-draft.${previous}.`) ||
          key.startsWith(`theorem-os.chat-reading.${previous}.`)
        )
          sessionStorage.removeItem(key);
      }
    } catch {
      /* In-memory ownership also resets when storage is unavailable. */
    }
    this.summaries = [];
    this.historyLoaded = false;
    this.historyFailed = false;
    this.capabilities = undefined;
    this.formalizations = [];
    this.providerId = '';
    this.model = '';
    this.environment = 'mathlib';
    this.effort = 'high';
    this.researchEffort = 'high';
    this.autoExplain = true;
    this.explanationLanguage = locale;
    this.participation = 'automatic';
    this.budgets = structuredClone(webFormalizationDefaults);
    this.hasDraftSettings = false;
    this.keyBusy = false;
    this.lastTaskRefresh = 0;
    this.lastListRefresh = 0;
    this.lastActionPoll = 0;
    this.liveShown.clear();
    this.liveSelected.clear();
    this.solveCache = undefined;
    this.guidanceFeedback = { runId: '', records: [], loading: false, error: '', readAt: 0 };
    this.draft = scope ? this.restoredDraft('home') : '';
    this.options.onNavigate('', 'replace');
    this.options.onSelection();
    this.draw();
    if (scope) void this.start();
  }
  private post<T>(url: string, body?: unknown) {
    return this.options.request<T>(url, {
      method: 'POST',
      ...(body === undefined ? {} : { body: JSON.stringify(body) }),
    });
  }
  async start(run?: WebRun) {
    const owner = this.ownerRevision;
    const route = this.currentId;
    if (route || !run) {
      const conversation = route ? this.open(route, 'replace') : undefined;
      await Promise.all([this.refreshLists(), conversation]);
    } else {
      // A successful attachment already refreshes the history. Sample runs do not attach.
      this.lastListRefresh = Date.now();
      const capabilities = this.loadCapabilities();
      await this.openRun(run);
      await capabilities;
      if (owner !== this.ownerRevision) return;
      if (!this.historyLoaded && !this.historyFailed) await this.refreshHistory();
    }
    if (owner === this.ownerRevision) this.schedule();
  }
  private async loadCapabilities() {
    const revision = ++this.capabilitiesRevision;
    try {
      const data = await this.options.request<{
        formalizations: WebFormalization[];
        generation: WebFormalizationCapabilities;
      }>('/api/formalizations');
      if (revision !== this.capabilitiesRevision) return;
      const changed = JSON.stringify(data.generation) !== JSON.stringify(this.capabilities);
      this.capabilities = data.generation;
      this.formalizations = data.formalizations;
      if (!this.providerId) {
        this.providerId =
          data.generation.providerId ??
          data.generation.providers?.[0]?.id ??
          this.options.session()?.providers[0]?.id ??
          '';
        if (!this.model) this.model = data.generation.model;
        if (!this.hasDraftSettings && data.generation.defaults)
          this.budgets = structuredClone(data.generation.defaults);
      }
      if (!this.currentId) this.readError = '';
      // A record list refresh should leave a conversation's reading position alone.
      if (!this.currentId || changed) this.draw();
      else this.drawHistory();
    } catch (error) {
      if (revision === this.capabilitiesRevision && !this.currentId) {
        this.readError = reason(error);
        this.draw();
      }
    }
  }
  private rememberDraft() {
    // Samples and a run whose conversation is still attaching do not own the home draft.
    if (!this.options.draftScope || (this.run && !this.conversation)) return;
    const id = this.draftId,
      editorId = this.editorDraftId;
    const quotes = this.draftQuoteBlocks();
    const editing = this.renderedDraftId === editorId;
    if (editing) {
      const input = this.composer.querySelector<HTMLTextAreaElement>('textarea');
      if (!this.editorText || (input && input.value !== this.editorText)) this.draftPositions.delete(editorId);
      else if (input)
        this.draftPositions.set(editorId, {
          start: input.selectionStart,
          end: input.selectionEnd,
          direction: input.selectionDirection,
          top: input.scrollTop,
        });
    }
    const settings: ChatDraftSettings = {
      providerId: this.providerId,
      model: this.model,
      environment: this.environment,
      autoExplain: this.autoExplain,
      explanationLanguage: this.explanationLanguage,
      effort: this.effort,
      ...(this.researchEffort !== this.effort ? { researchEffort: this.researchEffort } : {}),
      participation: this.participation,
      ...structuredClone(this.budgets),
    };
    const draft: ChatDraft = {
      text: this.draft,
      settings,
      ...(!this.currentId && this.originalBackup ? { originalBackup: this.originalBackup } : {}),
      ...(this.guidanceDraft ? { guidanceDraft: this.guidanceDraft } : {}),
      ...(this.pendingGuidance ? { pendingGuidance: this.pendingGuidance } : {}),
      ...(this.pendingMessage ? { pendingMessage: { ...this.pendingMessage } } : {}),
      ...(this.references.length ? { references: this.references } : {}),
    };
    this.drafts.set(id, draft);
    this.hasDraftSettings = true;
    const key = `theorem-os.chat-draft.${this.options.draftScope}.${id}`;
    const positionKey = `theorem-os.chat-draft.${this.options.draftScope}.${editorId}.position`;
    try {
      sessionStorage.setItem(key, encodeChatDraft(draft));
      if (quotes.length) sessionStorage.setItem(`${key}.quotes`, JSON.stringify(quotes));
      else sessionStorage.removeItem(`${key}.quotes`);
      if (editing) {
        const position = this.draftPositions.get(editorId);
        if (position) sessionStorage.setItem(positionKey, JSON.stringify(position));
        else sessionStorage.removeItem(positionKey);
      }
      this.unsavedDrafts.delete(id);
    } catch {
      this.unsavedDrafts.add(id);
      // Keep a previously saved guidance identity even if later edits could not be saved.
      if (!this.pendingGuidance)
        try {
          sessionStorage.removeItem(key);
          sessionStorage.removeItem(`${key}.quotes`);
          sessionStorage.removeItem(`${key}.position`);
          sessionStorage.removeItem(`${key}.guidance.position`);
        } catch {
          /* The current draft remains in memory. */
        }
    }
  }
  private downloadDraft() {
    const text = this.editorText || this.draft || this.guidanceDraft?.text || this.originalBackup?.text || '';
    const url = URL.createObjectURL(new Blob([text], { type: 'text/plain;charset=utf-8' }));
    const link = document.createElement('a');
    link.href = url;
    link.download = 'theorem-os-problem.txt';
    link.click();
    setTimeout(() => URL.revokeObjectURL(url), 1000);
  }
  private restoredDraft(id: string) {
    if (!this.quotedDrafts.has(id)) {
      let quotes: string[] = [];
      try {
        const saved: unknown = JSON.parse(
          sessionStorage.getItem(`theorem-os.chat-draft.${this.options.draftScope}.${id}.quotes`) ?? '[]',
        );
        if (Array.isArray(saved) && saved.every(block => typeof block === 'string' && block.length > 0)) quotes = saved;
      } catch {
        /* Plain drafts from earlier versions need no quote metadata. */
      }
      this.quotedDrafts.set(id, quotes);
    }
    let draft = this.drafts.get(id);
    if (!draft)
      try {
        const key = `theorem-os.chat-draft.${this.options.draftScope}.${id}`;
        const raw = sessionStorage.getItem(key);
        if (raw !== null)
          draft = decodeChatDraft(raw, () => {
            // Only the old shared guidance editor stored its selection under the discussion key.
            try {
              const position = sessionStorage.getItem(`${key}.position`);
              if (position !== null) {
                sessionStorage.setItem(`${key}.guidance.position`, position);
                sessionStorage.removeItem(`${key}.position`);
              }
            } catch {
              /* Restore the text even if its selection cannot be migrated. */
            }
          });
      } catch {
        /* In-memory drafts remain available. */
      }
    this.references = draft?.references ?? [];
    if (draft?.settings) {
      const {
        providerId,
        model,
        environment,
        effort,
        researchEffort,
        autoExplain,
        explanationLanguage,
        participation,
        maxRunSeconds,
        maxTotalTokens,
        research,
      } = editableChatSettings(
        draft.settings,
        !(id === 'home' || id.startsWith('edit-')) || this.submissionIdentity.unresolved,
      );
      Object.assign(this, {
        providerId,
        model,
        environment,
        effort,
        researchEffort: researchEffort ?? effort,
        ...automaticExplanationSettings(
          { autoExplain, explanationLanguage },
          locale,
          this.submissionIdentity.unresolved,
        ),
        participation,
      });
      this.budgets = { maxRunSeconds, maxTotalTokens, research: { ...webFormalizationDefaults.research, ...research } };
      this.hasDraftSettings = true;
    }
    this.originalBackup = id === 'home' ? draft?.originalBackup : undefined;
    this.guidanceDraft = draft?.guidanceDraft;
    this.pendingGuidance = draft?.pendingGuidance;
    this.guidanceErrorId = '';
    this.pendingMessage = draft?.pendingMessage ? { ...draft.pendingMessage } : undefined;
    this.messageErrorId = '';
    return draft?.text ?? '';
  }
  private restoreDraftPosition(id: string) {
    const input = this.composer.querySelector<HTMLTextAreaElement>('textarea');
    if (!input || !this.editorText) return;
    let position = this.draftPositions.get(id);
    if (!position) {
      try {
        const saved = JSON.parse(
          sessionStorage.getItem(`theorem-os.chat-draft.${this.options.draftScope}.${id}.position`) ?? 'null',
        );
        if (
          saved &&
          Number.isInteger(saved.start) &&
          saved.start >= 0 &&
          Number.isInteger(saved.end) &&
          saved.end >= saved.start &&
          ['forward', 'backward', 'none'].includes(saved.direction) &&
          Number.isFinite(saved.top) &&
          saved.top >= 0
        ) {
          position = saved as DraftPosition;
          this.draftPositions.set(id, position);
        }
      } catch {
        /* A draft can be restored without a saved editing position. */
      }
    }
    if (position) {
      input.setSelectionRange(position.start, position.end, position.direction);
      input.scrollTop = position.top;
    }
  }
  /** Only intact blocks inserted by the quote action can be removed automatically. */
  private draftQuoteBlocks() {
    const id = this.draftId,
      quotes: string[] = [];
    let offset = 0;
    for (const block of this.quotedDrafts.get(id) ?? []) {
      if (!this.draft.startsWith(block, offset)) break;
      quotes.push(block);
      offset += block.length;
    }
    this.quotedDrafts.set(id, quotes);
    return quotes;
  }
  private providers(): ChatProvider[] {
    const providers =
      this.capabilities?.providers ??
      (this.options.session()?.providers ?? []).map(provider => ({
        ...provider,
        defaultModel: provider.id === this.capabilities?.providerId ? this.capabilities.model : '',
        key: this.options.keyRequired(provider.id) ? ('required' as const) : ('saved' as const),
      }));
    const account = this.options.session()?.account;
    return account
      ? providers.map(provider => ({
          ...provider,
          key: account.savedKeys?.some(key => key.providerId === provider.id)
            ? 'saved'
            : account.serverKeys?.includes(provider.id)
              ? 'server'
              : 'required',
        }))
      : providers;
  }
  private async manageKey(method: 'PUT' | 'DELETE') {
    if (this.keyBusy || !this.options.session()?.account?.keyVault) return;
    const providerId = this.activeProviderId(),
      key = this.apiKey,
      generation = this.generation;
    if (method === 'PUT' && !key.trim()) return;
    const owner = this.options.session()?.draftOwner,
      ownerRevision = this.ownerRevision;
    this.keyBusy = true;
    this.keyNotice = '';
    this.draw();
    try {
      const { savedKeys } = await this.options.request<{ savedKeys: WebSavedKey[] }>(
        `/api/auth/keys/${encodeURIComponent(providerId)}`,
        { method, ...(method === 'PUT' ? { body: JSON.stringify({ apiKey: key.trim() }) } : {}) },
      );
      if (ownerRevision !== this.ownerRevision || this.options.session()?.draftOwner !== owner) return;
      this.options.onKeysChanged(savedKeys);
      if (generation === this.generation && providerId === this.activeProviderId()) {
        if (this.apiKey === key) this.apiKey = '';
        this.keyNotice = method === 'PUT' ? t('Key 已保存到你的账号') : t('已删除账号中保存的 Key');
        this.clearConnection();
      }
    } catch (error) {
      if (generation === this.generation && providerId === this.activeProviderId()) this.keyNotice = reason(error);
    } finally {
      if (ownerRevision === this.ownerRevision) {
        this.keyBusy = false;
        this.draw();
      }
    }
  }
  private activeProviderId() {
    return this.run?.providerId ?? this.formalization?.providerId ?? this.providerId;
  }
  private guidedAvailable() {
    const session = this.options.session();
    const provider = session?.providers.find(item => item.id === this.activeProviderId());
    return Boolean(session?.runtime.nativeTeam && provider && (provider.harness ?? 'codex') === 'codex');
  }
  private requestedParticipation() {
    return this.seed || this.submissionIdentity.unresolved || this.guidedAvailable() ? this.participation : 'automatic';
  }
  private activeModel() {
    return this.run?.model ?? this.formalization?.model ?? this.model;
  }
  private get tabKeyProvider() {
    const session = this.options.session();
    if (!session?.account?.keyVault)
      return session?.providers.find(provider => provider.id === this.activeProviderId());
  }
  private get tabKey() {
    const provider = this.tabKeyProvider;
    return provider && rememberedKey(ownedTabKeyStorage(this.options.session()), provider.id, provider.baseUrl);
  }
  private get activeKey() {
    return this.apiKey || this.tabKey || '';
  }
  private setRememberedKey(remember: boolean) {
    const provider = this.tabKeyProvider;
    if (!provider) return;
    const storage = ownedTabKeyStorage(this.options.session());
    if (!remember) {
      if (this.tabKey) forgetKey(storage);
    } else if (
      this.apiKey.trim() &&
      !rememberKey(storage, { providerId: provider.id, baseUrl: provider.baseUrl, apiKey: this.apiKey.trim() })
    ) {
      this.keyNotice = t('浏览器不允许保存，Key 只保留到这次提交');
    }
  }
  private clearConnection() {
    this.connectionRevision++;
    this.connection = undefined;
    this.checkingConnection = false;
  }
  private async checkConnection() {
    if (this.checkingConnection) return;
    const revision = ++this.connectionRevision;
    this.checkingConnection = true;
    this.connection = undefined;
    this.draw();
    try {
      const result = await this.post<{ status: 'available' | 'unknown'; message: string }>(
        `/api/providers/${encodeURIComponent(this.activeProviderId())}/check`,
        { apiKey: this.activeKey, model: this.activeModel() },
      );
      if (revision === this.connectionRevision) this.connection = { ...result, message: reason(result.message) };
    } catch (error) {
      if (revision === this.connectionRevision) this.connection = { status: 'error', message: reason(error) };
    } finally {
      if (revision === this.connectionRevision) {
        this.checkingConnection = false;
        this.draw();
      }
    }
  }
  private async startResearch(confirmStatement = false) {
    const item = this.formalization;
    if (
      !item ||
      item.runId ||
      this.startingResearch ||
      (item.status !== 'confirmed' &&
        !(confirmStatement && item.humanReview && item.status === 'review' && item.report))
    )
      return;
    if (!this.activeKey && this.options.keyRequired(this.activeProviderId())) {
      this.error = t('请在设置中填写 API Key 后发送。');
      this.draw();
      const settings = this.composer.querySelector<HTMLDetailsElement>('#formalize-settings');
      if (settings) settings.open = true;
      this.composer.querySelector<HTMLInputElement>('#formalize-key')?.focus();
      return;
    }
    const generation = this.generation;
    this.readRevision++;
    this.startingResearch = true;
    this.error = '';
    this.draw();
    try {
      if (item.status === 'review') {
        const { formalization } = await this.post<{ formalization: WebFormalization }>(
          `/api/formalizations/${item.id}/confirm`,
          { evidenceSha256: item.report!.evidenceSha256 },
        );
        if (generation !== this.generation) return;
        this.formalization = formalization;
        this.formalizations = this.formalizations.map(record =>
          record.id === formalization.id ? formalization : record,
        );
        this.draw();
      }
      const { formalization } = await this.post<{ formalization: WebFormalization }>(
        `/api/formalizations/${item.id}/research`,
        { apiKey: this.activeKey },
      );
      if (generation !== this.generation) return;
      this.formalization = formalization;
      this.formalizations = this.formalizations.map(record =>
        record.id === formalization.id ? formalization : record,
      );
      if (this.conversation) {
        const { conversation } = await this.options.request<{ conversation: WebConversation }>(
          `/api/conversations/${this.currentId}`,
          { signal: this.threadReads.signal },
        );
        if (generation !== this.generation) return;
        this.setConversation(conversation);
        await this.loadTask(generation);
      }
    } catch (error) {
      if (generation === this.generation) this.error = reason(error);
    } finally {
      if (generation === this.generation) {
        this.startingResearch = false;
        this.draw();
        this.schedule();
      }
    }
  }
  home(reset = true, resetAccountDraft = true) {
    const session = this.options.session();
    if (reset && resetAccountDraft && session)
      resetProblemDraftBinding(session.draftOwner ?? this.options.draftScope, 'natural');
    this.reading.select('');
    this.rememberDraft();
    this.changeThread();
    this.currentId = '';
    this.editedProblem = '';
    this.conversation = undefined;
    this.run = undefined;
    this.formalization = undefined;
    this.seed = undefined;
    this.guidanceDraft = undefined;
    this.pendingGuidance = undefined;
    this.guidanceErrorId = '';
    this.attachRunId = '';
    this.loading = false;
    this.submitting = false;
    this.error = '';
    this.readError = '';
    this.apiKey = '';
    this.keyNotice = '';
    this.startingResearch = false;
    this.clearConnection();
    if (reset) this.references = [];
    this.draft = reset ? '' : this.restoredDraft('home');
    if (reset) {
      this.pendingMessage = undefined;
      this.messageErrorId = '';
      this.originalBackup = undefined;
    }
    if (reset) {
      this.submissionIdentity.clear();
      this.environment = webTaskEnvironment;
      this.autoExplain = true;
      this.explanationLanguage = locale;
      this.rememberDraft();
    }
    document.body.dataset.chatArtifact = '';
    document.body.dataset.outputOpen = 'false';
    this.draw();
    this.options.onConversation();
  }
  /** Edits have their own saved input; returning home restores its independent unfinished question. */
  openEditedProblem(
    id: string,
    original?: string,
    mode: 'push' | 'replace' = 'push',
    _environment?: 'standard' | 'mathlib',
  ) {
    if (!readEditedProblemId(new URLSearchParams({ editProblem: id }))) return;
    const settings = historicalChatSettings(this.formalization, this.run, this.problemDraft().settings);
    this.home(false);
    this.editedProblem = id;
    this.draft = this.restoredDraft(this.draftId);
    const saved =
      this.drafts.has(this.draftId) ||
      (() => {
        try {
          return sessionStorage.getItem(`theorem-os.chat-draft.${this.options.draftScope}.${this.draftId}`) !== null;
        } catch {
          return false;
        }
      })();
    if (!saved && original !== undefined) {
      const { maxRunSeconds, maxTotalTokens, research, ...historical } = editableChatSettings(
        settings,
        this.submissionIdentity.unresolved,
      );
      Object.assign(this, historical, {
        researchEffort: historical.researchEffort ?? historical.effort,
        ...automaticExplanationSettings(historical, locale, this.submissionIdentity.unresolved),
      });
      this.budgets = { maxRunSeconds, maxTotalTokens, research: { ...research } };
      this.hasDraftSettings = true;
      this.draft = original;
      this.references = [];
    }
    this.rememberDraft();
    this.options.onNavigate('', mode, false, id);
    this.options.onSelection();
    this.draw();
    this.focus();
  }
  problemDraft(): Extract<ProblemDraftValue, { mode: 'natural' }> {
    return {
      mode: 'natural',
      text: this.draft,
      settings: {
        providerId: this.providerId,
        model: this.model,
        environment: this.environment,
        autoExplain: this.autoExplain,
        explanationLanguage: this.explanationLanguage,
        effort: this.effort,
        ...(this.researchEffort !== this.effort ? { researchEffort: this.researchEffort } : {}),
        participation: this.participation,
        ...structuredClone(this.budgets),
      },
    };
  }
  restoreProblemDraft(value: Extract<ProblemDraftValue, { mode: 'natural' }>) {
    this.home(false);
    this.keepOriginal();
    const { maxRunSeconds, maxTotalTokens, research, ...settings } = editableChatSettings(
      value.settings,
      this.submissionIdentity.unresolved,
    );
    Object.assign(this, settings, {
      researchEffort: settings.researchEffort ?? settings.effort,
      ...automaticExplanationSettings(settings, locale, this.submissionIdentity.unresolved),
    });
    this.budgets = { maxRunSeconds, maxTotalTokens, research: { ...research } };
    this.hasDraftSettings = true;
    this.draft = value.text;
    this.apiKey = '';
    this.clearConnection();
    this.rememberDraft();
    this.draw();
    this.focus();
  }
  private keepOriginal() {
    if (!this.currentId && this.draft.trim() && !this.originalBackup) {
      const value = this.problemDraft();
      this.originalBackup = { text: value.text, settings: value.settings };
    }
  }
  private recoverOriginal() {
    const backup = this.originalBackup;
    if (!backup) return;
    this.originalBackup = undefined;
    if (backup.settings) {
      const { maxRunSeconds, maxTotalTokens, research, ...settings } = editableChatSettings(
        backup.settings,
        this.submissionIdentity.unresolved,
      );
      Object.assign(this, settings, {
        researchEffort: settings.researchEffort ?? settings.effort,
        ...automaticExplanationSettings(settings, locale, this.submissionIdentity.unresolved),
      });
      this.budgets = { maxRunSeconds, maxTotalTokens, research: { ...research } };
    }
    this.draft = backup.text;
    this.apiKey = '';
    this.clearConnection();
    this.rememberDraft();
    this.draw();
    this.focus();
  }
  fillOriginal(original: string) {
    if (original !== this.draft) this.keepOriginal();
    this.quotedDrafts.delete(this.draftId);
    this.draft = original;
    this.rememberDraft();
    this.draw();
    this.focus();
  }
  prepareOriginal(original: string, _environment: 'standard' | 'mathlib') {
    this.home(false);
    this.keepOriginal();
    if (!this.submissionIdentity.unresolved) this.environment = webTaskEnvironment;
    this.fillOriginal(original);
    requestAnimationFrame(() =>
      this.composer
        .querySelector<HTMLTextAreaElement>('textarea')
        ?.scrollIntoView({ block: 'center', behavior: 'instant' }),
    );
  }
  revealMessage(id: string) {
    const message = this.thread.querySelector<HTMLElement>(`[data-message-id="${CSS.escape(id)}"]`);
    if (!message) return false;
    this.thread
      .querySelectorAll('.chat-search-target')
      .forEach(element => element.classList.remove('chat-search-target'));
    message.classList.add('chat-search-target');
    message.tabIndex = -1;
    message.scrollIntoView({ block: 'center', behavior: 'instant' });
    message.focus({ preventScroll: true });
    this.reading.revealed();
    return true;
  }
  includeLibraryReference(reference: ChatLibraryReference) {
    if (!this.options.draftScope || this.loading || this.submitting || (this.currentId && !this.conversation))
      return false;
    const id = libraryReferenceId(reference);
    const guidance = this.activeGuidance;
    const references = [
      ...(guidance ? (guidance.references ?? []) : this.references).filter(item => libraryReferenceId(item) !== id),
      reference,
    ];
    if (guidance) this.guidanceDraft = { ...guidance, references };
    else this.references = references;
    this.rememberDraft();
    this.draw();
    this.focus();
    return true;
  }
  includeProblemDraft(text: string, environment: 'standard' | 'mathlib', independentId?: string) {
    if (!this.options.draftScope || this.loading || this.submitting || this.currentId || this.run || this.seed)
      return false;
    if (independentId) {
      this.openEditedProblem(independentId, text, 'push', environment);
      return true;
    }
    if (!this.submissionIdentity.unresolved) this.environment = webTaskEnvironment;
    if (!this.draft.includes(text)) this.draft += `${this.draft ? '\n\n' : ''}${text}`;
    this.rememberDraft();
    this.draw();
    this.focus();
    return true;
  }
  libraryReferenceFailed(message: string) {
    this.error = message;
    this.draw();
  }
  useRunKey(id: string, key: string) {
    if (this.runId === id) {
      this.apiKey = key;
      this.clearConnection();
      this.draw();
    }
  }
  focus() {
    this.composer.querySelector<HTMLTextAreaElement>('textarea')?.focus({ preventScroll: true });
  }
  private async readConversation(id: string): Promise<ConversationSnapshot> {
    const previous = this.recentConversations.get(id);
    const knownTag = previous?.etag;
    let etag: string | null = null;
    const result = await this.options.request<{ conversation: WebConversation }>(
      `/api/conversations/${encodeURIComponent(id)}`,
      {
        signal: this.threadReads.signal,
        firstResponseTimeoutMs: 6000,
        ...(knownTag ? { headers: { 'If-None-Match': knownTag } } : {}),
      },
      value => {
        etag = value;
      },
    );
    if (result?.conversation) return { conversation: result.conversation, etag };
    if (result === undefined && previous && knownTag && this.recentConversations.get(id) === previous) return previous;
    throw Object.assign(new Error(t('服务器返回了无法读取的响应')), { status: 0 });
  }
  private setConversation(conversation: WebConversation, etag: string | null = null) {
    this.reading.select(conversation.id);
    this.recentConversations.delete(conversation.id);
    this.recentConversations.set(conversation.id, { conversation, etag });
    if (this.recentConversations.size > 8) {
      const oldest = this.recentConversations.keys().next().value;
      if (oldest) this.recentConversations.delete(oldest);
    }
    this.conversation = conversation;
    this.currentId = conversation.id;
    this.readError = '';
    this.options.onConversation();
    const message = this.pendingMessage;
    if (
      message &&
      conversation.messages.some(
        item => item.role === 'user' && item.kind === 'text' && item.requestId === message.requestId,
      )
    ) {
      // The receipt can arrive through a refresh after the POST response was lost. Only consume its own draft.
      this.pendingMessage = undefined;
      if (withLibraryReferences(this.draft, this.references, locale) === message.text) {
        this.draft = '';
        this.references = [];
      }
      if (this.messageErrorId === message.requestId) {
        this.error = '';
        this.messageErrorId = '';
      }
      this.rememberDraft();
    }
    const pending = this.pendingGuidance;
    const status = pending && this.guidanceMessage(conversation, pending)?.guidance?.receipt?.status;
    if (pending && ((status && status !== 'unknown') || (conversation.runId && conversation.runId !== pending.runId))) {
      this.pendingGuidance = undefined;
      if (this.guidanceErrorId === pending.input.id) {
        this.error = '';
        this.guidanceErrorId = '';
      }
      const draft = this.guidanceDraft;
      if (
        draft &&
        status &&
        ['queued', 'delivered', 'deferred'].includes(status) &&
        draft.runId === pending.runId &&
        draft.taskRef?.id === pending.input.taskRef?.id &&
        draft.taskRef?.version === pending.input.taskRef?.version &&
        draft.text === pending.draft.text &&
        withLibraryReferences(draft.text.trim(), draft.references ?? [], pending.draft.locale) === pending.input.text
      ) {
        this.guidanceDraft = undefined;
      }
      this.rememberDraft();
    }
    this.draw();
  }
  private changeThread() {
    this.threadReads.abort();
    this.threadReads = new AbortController();
    this.threadRetryAt = 0;
    this.taskRead = undefined;
    this.taskReadError = '';
    this.lastTaskRefresh = 0;
    return ++this.generation;
  }
  private threadReadFailed(error: unknown) {
    const status = error && typeof error === 'object' && 'status' in error ? error.status : undefined;
    this.readError = reason(error);
    const retryAt =
      error && typeof error === 'object' && 'retryAt' in error && typeof error.retryAt === 'number' ? error.retryAt : 0;
    if (status === 401 || status === 404 || (status === 403 && !retryAt)) {
      if (status === 401) this.clearRecentConversations();
      else this.recentConversations.delete(this.currentId);
      if (this.conversation) {
        this.conversation = undefined;
        this.run = undefined;
        this.formalization = undefined;
        this.taskRead?.controller.abort();
        this.taskRead = undefined;
        this.taskReadError = '';
        this.options.onSelection();
      }
    }
    const now = Date.now();
    // Give a temporary failure one prompt recovery attempt before returning to the normal refresh interval.
    const transient = status === 0 || (typeof status === 'number' && status >= 500 && status < 600);
    const retrySoon = transient && !this.threadRetryAt;
    this.threadRetryAt = retryAt > now ? retryAt : retrySoon ? now + 1200 : 0;
  }
  async open(id: string, mode: 'push' | 'replace' = 'push') {
    if (this.currentId === id && (this.conversation || this.loading)) {
      this.options.onNavigate(id, mode);
      if (!this.loading) this.focus();
      return;
    }
    this.reading.select(id);
    this.rememberDraft();
    const generation = this.changeThread();
    this.currentId = id;
    this.editedProblem = '';
    this.conversation = undefined;
    this.run = undefined;
    this.formalization = undefined;
    this.guidanceDraft = undefined;
    this.pendingGuidance = undefined;
    this.seed = undefined;
    this.attachRunId = '';
    this.loading = true;
    this.submitting = false;
    this.error = '';
    this.readError = '';
    this.apiKey = '';
    this.keyNotice = '';
    this.startingResearch = false;
    this.clearConnection();
    this.draft = this.restoredDraft(id);
    this.options.onNavigate(id, mode);
    this.options.onSelection();
    this.draw();
    try {
      const { conversation, etag } = await this.readConversation(id);
      if (generation !== this.generation) return;
      this.setConversation(conversation, etag);
      const task = this.loadTask(generation);
      this.loading = false;
      this.draw();
      this.schedule();
      await task;
    } catch (error) {
      if (generation === this.generation) this.threadReadFailed(error);
    } finally {
      if (generation === this.generation) {
        this.loading = false;
        this.draw();
        this.schedule();
      }
    }
  }
  async openRun(run: WebRun) {
    if (this.runId === run.id && this.conversation) {
      this.observe(run);
      return;
    }
    if (this.attachRunId === run.id) {
      this.observe(run);
      return;
    }
    this.reading.select('');
    this.rememberDraft();
    const generation = this.changeThread(),
      owner = this.ownerRevision;
    this.currentId = '';
    this.editedProblem = '';
    this.references = [];
    this.conversation = undefined;
    this.run = run;
    this.formalization = undefined;
    this.guidanceDraft = undefined;
    this.pendingGuidance = undefined;
    this.pendingMessage = undefined;
    this.messageErrorId = '';
    this.seed = undefined;
    this.attachRunId = run.id;
    this.loading = !this.options.isSample(run);
    this.error = '';
    this.readError = '';
    this.draft = '';
    this.apiKey = '';
    this.keyNotice = '';
    this.submitting = false;
    this.startingResearch = false;
    this.clearConnection();
    this.draw();
    if (this.options.isSample(run)) return;
    try {
      const { conversation } = await this.post<{ conversation: WebConversation }>('/api/conversations', {
        runId: run.id,
      });
      if (generation !== this.generation) return;
      this.draft = this.restoredDraft(conversation.id);
      this.setConversation(conversation);
      this.options.onNavigate(conversation.id, 'replace', true);
      const task = this.loadTask(generation);
      this.loading = false;
      this.draw();
      this.schedule();
      await Promise.all([task, owner === this.ownerRevision ? this.refreshHistory() : undefined]);
    } catch (error) {
      if (generation === this.generation) this.error = reason(error);
    } finally {
      if (generation === this.generation) {
        this.loading = false;
        this.draw();
        this.schedule();
      }
    }
  }
  observe(run: WebRun) {
    if (this.runId !== run.id) return;
    this.run = retainLatestRun(run, this.run);
    this.draw();
  }
  private loadTask(generation: number) {
    const conversation = this.conversation,
      revision = this.readRevision;
    if (!conversation || generation !== this.generation) return;
    if (this.taskRead?.revision === revision && sameTaskLinks(this.taskRead.links, conversation))
      return this.taskRead.pending;
    this.taskRead?.controller.abort();
    const controller = new AbortController();
    const signal = AbortSignal.any([this.threadReads.signal, controller.signal]);
    const current = () =>
      !signal.aborted &&
      generation === this.generation &&
      revision === this.readRevision &&
      sameTaskLinks(conversation, this.conversation);
    this.lastTaskRefresh = Date.now();
    const pending = this.readTask(conversation, signal, current)
      .then(() => {
        if (current()) this.taskReadError = '';
      })
      .catch(error => {
        if (current()) this.taskReadError = reason(error);
      })
      .finally(() => {
        if (this.taskRead?.pending !== pending) return;
        this.taskRead = undefined;
        this.draw();
        this.schedule();
      });
    this.taskRead = { links: conversation, revision, controller, pending };
    return pending;
  }
  private async readTask(conversation: WebConversation, signal: AbortSignal, current: () => boolean) {
    const init = { signal };
    const readRun = async (id: string) => {
      // Live updates and the workbench's fallback poll already maintain this list.
      const listed = this.options.connected() && this.options.runs().find(run => run.id === id);
      return listed || (await this.options.request<{ run: WebRun }>(`/api/runs/${id}`, init)).run;
    };
    const [formal, run] = await Promise.allSettled([
      conversation.formalizationId
        ? this.options.request<{ formalization: WebFormalization }>(
            `/api/formalizations/${conversation.formalizationId}`,
            init,
          )
        : undefined,
      conversation.runId ? readRun(conversation.runId) : undefined,
    ]);
    if (!current()) return;
    const failed = [formal, run].find(
      result =>
        result.status === 'rejected' &&
        !(result.reason && typeof result.reason === 'object' && result.reason.status === 404),
    );
    if (failed?.status === 'rejected') throw failed.reason;
    let formalization = formal.status === 'fulfilled' ? formal.value?.formalization : undefined;
    if (!conversation.followFormalization && conversation.runId && formalization?.runId !== conversation.runId)
      formalization = undefined;
    let received = run.status === 'fulfilled' ? run.value : undefined;
    // A compiled revision can be published while the conversation response still names the previous candidate.
    const currentRunId = formalization?.runId ?? conversation.runId;
    if (currentRunId && currentRunId !== conversation.runId) {
      received = await readRun(currentRunId);
      if (!current()) return;
    } else if (currentRunId && run.status === 'rejected') throw run.reason;
    const next = received && retainLatestRun(received, this.run);
    const hadRun = this.run;
    this.formalization = formalization;
    if (formalization)
      this.formalizations = [formalization, ...this.formalizations.filter(item => item.id !== formalization.id)];
    this.run = next;
    if (next || hadRun) this.options.onSelection(next);
  }
  async refreshHistory() {
    const revision = ++this.historyRevision;
    try {
      const { conversations } = await this.options.request<{ conversations: WebConversationSummary[] }>(
        '/api/conversations',
      );
      if (revision !== this.historyRevision) return;
      this.summaries = conversations;
      this.historyLoaded = true;
      this.historyFailed = false;
      this.drawHistory();
      this.updateOverview();
    } catch {
      // Keep a loaded history on a transient read error; one never loaded says so instead of looking empty.
      if (revision === this.historyRevision && !this.historyLoaded) {
        this.historyFailed = true;
        this.drawHistory();
      }
    }
  }
  private refreshLists() {
    if (this.listRead) return this.listRead;
    this.lastListRefresh = Date.now();
    const pending = Promise.all([this.loadCapabilities(), this.refreshHistory()]).finally(() => {
      if (this.listRead === pending) this.listRead = undefined;
    });
    return (this.listRead = pending);
  }
  private schedule() {
    clearTimeout(this.timer);
    if (!this.options.draftScope || !navigator.onLine) return;
    const pending = this.conversation?.messages.some(message => message.status === 'pending');
    const reviewing = backgroundReviewPending(
      this.formalization?.backgroundReview ?? this.formalization?.report?.backgroundReview,
    );
    if (document.hidden && (!reviewing || this.readError)) return;
    // A completed formalization can overtake the conversation response that first linked it.
    // Keep refreshing until that conversation has also attached the proof run.
    const unlinkedRun = Boolean(
      this.formalization?.runId && this.conversation && this.conversation.runId !== this.formalization.runId,
    );
    // Nothing in progress: a slow check, since returning to the tab refreshes at once. A fast idle poll on every open tab
    // reached the site's per-address request limit.
    const interval = document.hidden
      ? 15_000
      : pending
        ? 500
        : running(this.run) || running(this.formalization) || unlinkedRun || reviewing
          ? 1500
          : this.answers.generating(this.run?.id)
            ? 5000
            : 30_000;
    const wait = this.threadRetryAt - Date.now();
    const ready = !this.refreshing && !this.loading && !this.submitting && !this.startingResearch;
    const delay = this.threadRetryAt && ready ? Math.max(0, wait) : Math.max(interval, wait);
    this.timer = setTimeout(() => void this.refresh(), Math.min(delay, 2_147_483_647));
  }
  async refresh() {
    if (!this.options.draftScope) return;
    const reviewing = backgroundReviewPending(
      this.formalization?.backgroundReview ?? this.formalization?.report?.backgroundReview,
    );
    if (
      !navigator.onLine ||
      this.refreshing ||
      this.loading ||
      this.submitting ||
      this.startingResearch ||
      this.threadRetryAt > Date.now() ||
      (document.hidden && (!reviewing || this.readError))
    ) {
      this.schedule();
      return;
    }
    this.refreshing = true;
    const generation = this.generation,
      revision = this.readRevision,
      owner = this.ownerRevision;
    try {
      if (this.currentId) {
        const { conversation, etag } = await this.readConversation(this.currentId);
        if (generation !== this.generation || revision !== this.readRevision) return;
        const linkChanged = !this.conversation || !sameTaskLinks(conversation, this.conversation);
        if (conversation !== this.conversation) this.setConversation(conversation, etag);
        else if (this.readError) {
          this.readError = '';
          this.draw();
        }
        const runId = this.conversation?.runId;
        const runIsSynced =
          runId &&
          this.run?.id === runId &&
          this.options.connected() &&
          this.options.runs().some(run => run.id === runId);
        // The shared run list already updates a linked run. Formalization has its own status to poll.
        const taskNeedsRefresh = this.conversation?.formalizationId || (runId && !runIsSynced);
        if (linkChanged || (taskNeedsRefresh && Date.now() - this.lastTaskRefresh >= 1500)) {
          void this.loadTask(generation);
        }
        this.threadRetryAt = 0;
      }
      if (generation !== this.generation) return;
      if (Date.now() - this.lastAnswerRefresh >= (this.answers.generating(this.run?.id) ? 5000 : 30_000)) {
        this.lastAnswerRefresh = Date.now();
        this.answers.refresh(this.run);
      }
      if (Date.now() - this.lastListRefresh >= 6000) void this.refreshLists();
    } catch (error) {
      if (generation === this.generation && revision === this.readRevision) {
        this.threadReadFailed(error);
        this.draw();
      }
    } finally {
      if (owner === this.ownerRevision) {
        this.refreshing = false;
        this.schedule();
      }
    }
  }
  private async submit(retryText?: string, prepareEditedProblem = false) {
    if (!this.options.draftScope) return;
    if (this.activeGuidance && retryText === undefined) {
      await this.sendGuidance();
      return;
    }
    if (
      this.loading ||
      (this.currentId && !this.conversation) ||
      this.awaitingDiscussionModel ||
      this.submitting ||
      !(this.pendingMessage?.text ?? retryText ?? this.draft).trim()
    )
      return;
    // A received task can be reattached without starting it again. Editing its original instead needs an explicit choice.
    if (
      this.seed &&
      retryText === undefined &&
      withLibraryReferences(this.draft, this.references, locale) !== this.seed.original
    ) {
      this.draw();
      return;
    }
    const generation = this.generation,
      owner = this.ownerRevision,
      seed = this.seed,
      conversation = this.conversation,
      key = this.activeKey,
      draftText = this.draft,
      references = this.references;
    const message = conversation
      ? (this.pendingMessage ?? {
          requestId: crypto.randomUUID(),
          text: retryText ?? withLibraryReferences(draftText, references, locale),
        })
      : undefined;
    const text = seed?.original ?? message?.text ?? retryText ?? withLibraryReferences(draftText, references, locale);
    if (conversation?.messages.some(message => message.kind === 'text' && message.status === 'pending')) return;
    const session = this.options.session();
    if (!conversation && !seed && !this.submissionIdentity.unresolved) this.environment = webTaskEnvironment;
    const accountDraft =
      !conversation && !seed && session?.account
        ? captureProblemDraftSubmission(session.draftOwner ?? this.options.draftScope, this.problemDraft())
        : undefined;
    this.readRevision++;
    this.submitting = true;
    this.error = '';
    this.guidanceErrorId = '';
    this.draw();
    try {
      let next: WebConversation;
      let requestId: string | undefined;
      if (conversation) {
        this.pendingMessage = message;
        this.messageErrorId = '';
        this.rememberDraft();
        const input: WebConversationRequest = { text, apiKey: key, requestId: message!.requestId };
        ({ conversation: next } = await this.post<{ conversation: WebConversation }>(
          `/api/conversations/${conversation.id}/messages`,
          input,
        ));
      } else {
        const settings = {
          providerId: this.providerId,
          model: this.model.trim(),
          environment: this.environment,
          effort: this.effort,
          autoExplain: this.autoExplain,
          explanationLanguage: this.explanationLanguage,
          ...(this.researchEffort !== this.effort ? { researchEffort: this.researchEffort } : {}),
          ...this.budgets,
          ...(this.requestedParticipation() === 'guided' ? { humanReview: true } : {}),
        };
        const input = { original: text, ...settings, apiKey: key, solve: true };
        let formalization = seed;
        if (!formalization) {
          requestId = await this.submissionIdentity.prepare(input);
          if (owner !== this.ownerRevision) return;
          ({ formalization } = await this.post<{ formalization: WebFormalization }>('/api/formalizations', {
            ...input,
            requestId,
          }));
          if (owner !== this.ownerRevision) return;
          const createdId = formalization.id;
          this.formalizations = [formalization, ...this.formalizations.filter(item => item.id !== createdId)];
          if (generation === this.generation) this.seed = formalization;
          const archived = await completeProblemDraftSubmission(
            accountDraft,
            { kind: 'formalization', id: formalization.id },
            this.options.request,
          );
          if (owner !== this.ownerRevision) return;
          if (!archived && generation === this.generation) this.error = t('任务已创建，草稿归档待同步。');
        }
        ({ conversation: next } = await this.post<{ conversation: WebConversation }>('/api/conversations', {
          formalizationId: formalization.id,
        }));
      }
      if (owner !== this.ownerRevision) return;
      // Persist the originating conversation even if the user has already opened a new one.
      void this.refreshHistory();
      if (generation !== this.generation) return;
      if (requestId) this.submissionIdentity.clear(requestId);
      else if (seed) this.submissionIdentity.clear();
      const editedProblem = Boolean(seed && withLibraryReferences(this.draft, this.references, locale) !== text);
      if (
        !conversation &&
        this.draft === draftText &&
        ((!seed && retryText === undefined) || withLibraryReferences(this.draft, this.references, locale) === text)
      )
        this.draft = '';
      if (!conversation && this.references === references && !editedProblem) this.references = [];
      if (!conversation) this.rememberDraft();
      // Changes made while recovering the old task belong to the next problem, not to that task's discussion.
      if (editedProblem) {
        this.draft = '';
        this.references = [];
      }
      this.editedProblem = '';
      this.seed = undefined;
      this.setConversation(next);
      this.rememberDraft();
      this.options.onNavigate(next.id, conversation ? 'replace' : 'push');
      const settings = this.composer.querySelector<HTMLDetailsElement>('.chat-composer-settings[open]');
      if (settings) settings.open = false;
      if (!conversation || !sameTaskLinks(conversation, next)) void this.loadTask(generation);
      if (prepareEditedProblem && editedProblem) {
        this.home(false);
        this.options.onNavigate('', 'push');
        this.options.onSelection();
        this.focus();
        this.schedule();
        return;
      }
      this.reading.bottom();
      this.focus();
    } catch (error) {
      if (generation === this.generation) {
        this.error = reason(error);
        if (message) {
          this.messageErrorId = message.requestId;
          // A definitive refusal did not accept this send. Let the reader correct its draft or key.
          const status = error && typeof error === 'object' && 'status' in error ? error.status : undefined;
          if (
            typeof status === 'number' &&
            status >= 400 &&
            status < 500 &&
            this.pendingMessage?.requestId === message.requestId
          ) {
            this.pendingMessage = undefined;
            this.messageErrorId = '';
            this.rememberDraft();
          }
        }
      }
    } finally {
      if (generation === this.generation) {
        this.submitting = false;
        this.draw();
        this.schedule();
      }
    }
  }
  private async stop() {
    const id = this.currentId,
      generation = this.generation;
    if (!id || this.submitting) return;
    this.readRevision++;
    this.submitting = true;
    this.draw();
    try {
      const { conversation } = await this.post<{ conversation: WebConversation }>(`/api/conversations/${id}/stop`);
      if (generation === this.generation) this.setConversation(conversation);
    } catch (error) {
      if (generation === this.generation) this.error = reason(error);
    } finally {
      if (generation === this.generation) {
        this.submitting = false;
        this.draw();
      }
    }
  }
  private beginGuidance(text?: string, taskId?: string) {
    const run = this.run;
    if (!run || !this.conversation || this.loading || this.submitting) return;
    this.rememberDraft();
    const draft = this.guidanceDraft ?? { runId: run.id, text: '', active: false };
    const alreadyIncluded = text && `\n\n${draft.text}\n\n`.includes(`\n\n${text}\n\n`);
    const nextText = text && !alreadyIncluded ? [draft.text, text].filter(Boolean).join('\n\n') : draft.text;
    this.guidanceDraft = { ...draft, active: true, text: nextText };
    if (taskId !== undefined) this.selectGuidanceTarget(taskId);
    this.rememberDraft();
    this.error = '';
    this.draw();
    this.focus();
  }
  private leaveGuidance() {
    const draft = this.activeGuidance;
    if (!draft) return;
    this.rememberDraft();
    this.guidanceDraft = draft.text || draft.references?.length ? { ...draft, active: false } : undefined;
  }
  private questionStep(entry: ThinkingStep) {
    const quote = quoteThinkingStep(entry);
    this.reading.capture();
    if (!this.draft.includes(quote)) {
      const blocks = this.draftQuoteBlocks(),
        block = `${quote}\n\n`;
      this.draft = `${block}${this.draft}`;
      this.quotedDrafts.set(this.draftId, [block, ...blocks]);
      this.rememberDraft();
    }
    this.draw();
    this.focus();
    const input = this.composer.querySelector<HTMLTextAreaElement>('textarea');
    if (input) {
      input.setSelectionRange(input.value.length, input.value.length);
      input.scrollTop = input.scrollHeight;
    }
  }
  private undoStepQuote() {
    const [block, ...remaining] = this.draftQuoteBlocks();
    if (!block) return;
    this.draft = this.draft.slice(block.length);
    this.quotedDrafts.set(this.draftId, remaining);
    this.rememberDraft();
    this.draw();
    this.focus();
    const input = this.composer.querySelector<HTMLTextAreaElement>('textarea');
    if (input) {
      input.setSelectionRange(input.value.length, input.value.length);
      input.scrollTop = input.scrollHeight;
    }
  }
  private selectGuidanceTarget(id: string) {
    const run = this.run,
      draft = this.activeGuidance;
    if (!run || !draft) return;
    const task = run.observation?.inspection.tasks.find(task => task.id === id);
    if (id && !task) return;
    this.guidanceDraft = {
      ...draft,
      runId: run.id,
      taskRef: task ? { id: task.id, version: task.version } : undefined,
    };
  }
  private guidanceMessage(
    conversation: WebConversation,
    { runId, input }: Pick<ChatPendingGuidance, 'runId' | 'input'>,
  ) {
    return conversation.messages.find(
      message => message.guidance?.runId === runId && message.guidance.input.id === input.id,
    );
  }
  private async sendGuidance(retry?: Pick<ChatPendingGuidance, 'runId' | 'input'>) {
    const conversation = this.conversation,
      run = this.run,
      observation = run?.observation,
      generation = this.generation,
      owner = this.ownerRevision;
    if (!conversation || this.submitting || this.loading || !this.options.draftScope) return;
    let attempt = retry;
    if (retry && this.pendingGuidance && retry.input.id !== this.pendingGuidance.input.id) return;
    if (!attempt) {
      const draft = this.activeGuidance;
      if (
        this.pendingGuidance ||
        conversation.messages.some(
          message => message.guidance?.runId === conversation.runId && message.status === 'pending',
        )
      )
        return;
      if (!draft?.text.trim() || !observation || run?.status !== 'running') return;
      if (draft.runId !== run.id || conversation.runId !== run.id) {
        this.error = t('指导关联的研究已变化，请重新选择指导对象。');
        this.draw();
        return;
      }
      const taskRef = draft.taskRef;
      if (
        taskRef &&
        !observation.inspection.tasks.some(task => task.id === taskRef.id && task.version === taskRef.version)
      ) {
        this.error = t('任务版本已变化，请核对指导内容，再确认当前任务版本。');
        this.draw();
        return;
      }
      const input: ChatPendingGuidance['input'] = {
        id: crypto.randomUUID(),
        text: withLibraryReferences(draft.text.trim(), draft.references ?? [], locale),
        recipient: taskRef ? { kind: 'task', id: taskRef.id } : { kind: 'lead' },
        ...(taskRef ? { taskRef } : {}),
        observationRef: { sequence: observation.sequence, stateDigest: observation.snapshot.stateDigest },
      };
      this.pendingGuidance = { runId: run.id, input, draft: { text: draft.text, locale } };
      attempt = this.pendingGuidance;
      this.rememberDraft();
      if (this.unsavedDrafts.has(this.draftId)) {
        this.pendingGuidance = undefined;
        this.rememberDraft();
        this.draw();
        return;
      }
    }
    const { runId, input } = attempt;
    const url = `/api/conversations/${conversation.id}`;
    let posting = false;
    let recorded = false;
    this.readRevision++;
    this.submitting = true;
    this.error = '';
    this.guidanceErrorId = '';
    this.draw();
    try {
      if (retry) {
        const { conversation: latest } = await this.options.request<{ conversation: WebConversation }>(url);
        if (generation !== this.generation || owner !== this.ownerRevision) return;
        this.setConversation(latest);
        const message = this.guidanceMessage(latest, attempt);
        recorded = Boolean(message);
        const status = message?.guidance?.receipt?.status;
        if (status && status !== 'unknown') {
          this.reading.bottom();
          return;
        }
        if (latest.runId !== runId) {
          this.error = t('指导关联的研究已变化，请重新选择指导对象。');
          return;
        }
      }
      posting = true;
      const { conversation: next } = await this.post<{ conversation: WebConversation }>(`${url}/guidance`, {
        ...input,
        runId,
      });
      if (owner !== this.ownerRevision) return;
      void this.refreshHistory();
      if (generation !== this.generation) return;
      this.setConversation(next);
      await this.loadTask(generation);
      if (generation === this.generation) this.reading.bottom();
    } catch (error) {
      if (generation !== this.generation) return;
      this.error = reason(error);
      this.guidanceErrorId = input.id;
      const status = error && typeof error === 'object' && 'status' in error ? error.status : undefined;
      const refused = typeof status === 'number' && status >= 400 && status < 500 && status !== 408 && status !== 499;
      // On retry, an invalid or oversized payload is final. A temporary refusal doesn't settle the first attempt.
      const payloadRejected =
        status === 413 || (status === 400 && this.error === t('请检查指导对象、任务版本与内容。'));
      if (posting && !recorded && (retry ? payloadRejected : refused) && this.pendingGuidance?.input.id === input.id) {
        this.pendingGuidance = undefined;
        this.guidanceErrorId = '';
        this.rememberDraft();
      }
    } finally {
      if (generation === this.generation) {
        this.submitting = false;
        this.draw();
        this.schedule();
      }
    }
  }
  private recoverGuidance(message: WebConversationMessage) {
    if (message.guidance) void this.sendGuidance(message.guidance);
  }
  /** Takes back a queued note. The run settles it under its delivery lock, so a note already handed to an agent stays delivered. */
  private withdrawing = new Set<string>();
  /** Why a withdrawal did not happen, shown on that note rather than as a retryable thread error. */
  private withdrawalNotes = new Map<string, string>();
  private async withdrawGuidance(message: WebConversationMessage) {
    const conversation = this.conversation,
      generation = this.generation,
      owner = this.ownerRevision,
      guidanceId = message.guidance?.input.id;
    if (!conversation || !guidanceId || this.withdrawing.has(guidanceId)) return;
    this.withdrawing.add(guidanceId);
    this.withdrawalNotes.delete(guidanceId);
    this.readRevision++;
    this.draw();
    try {
      const { conversation: next, withdrawal } = await this.post<{
        conversation: WebConversation;
        withdrawal: { status: string; reason?: string };
      }>(`/api/conversations/${conversation.id}/guidance-withdraw`, { id: crypto.randomUUID(), guidanceId });
      if (owner !== this.ownerRevision || generation !== this.generation) return;
      if (withdrawal.status === 'rejected')
        this.withdrawalNotes.set(
          guidanceId,
          withdrawal.reason === 'math_guidance_already_delivered'
            ? t('这条指导已经送达 Agent，无法撤回。')
            : t('这条指导现在不能撤回。'),
        );
      else if (withdrawal.status !== 'withdrawn')
        this.withdrawalNotes.set(guidanceId, t('撤回结果尚未确认，可以稍后再试一次。'));
      this.setConversation(next);
    } catch (error) {
      if (generation === this.generation) this.withdrawalNotes.set(guidanceId, reason(error));
    } finally {
      this.withdrawing.delete(guidanceId);
      if (generation === this.generation) {
        this.readRevision++;
        this.draw();
      }
    }
  }
  private async cancelTask() {
    if (this.run && !running(this.formalization)) {
      this.options.onCancelRun(this.run);
      return;
    }
    const id = this.formalization?.id,
      generation = this.generation;
    if (!id) return;
    this.readRevision++;
    try {
      // Attempt both stops even if one request fails; the server also stops a review's linked proof.
      const [review, proof] = await Promise.allSettled([
        this.post<{ formalization: WebFormalization }>(`/api/formalizations/${id}/cancel`),
        this.run && running(this.run) ? this.post<{ run: WebRun }>(`/api/runs/${this.run.id}/cancel`) : undefined,
      ]);
      if (generation === this.generation) {
        this.readRevision++;
        this.capabilitiesRevision++;
        if (review.status === 'fulfilled') {
          this.formalization = review.value.formalization;
          this.formalizations = this.formalizations.map(item => (item.id === id ? review.value.formalization : item));
        }
        if (proof.status === 'fulfilled' && proof.value) this.run = retainLatestRun(proof.value.run, this.run);
        await this.loadTask(generation);
        if (generation === this.generation) {
          const failed = [review, proof].find(result => result.status === 'rejected');
          this.error =
            failed?.status === 'rejected' && (running(this.formalization) || running(this.run))
              ? reason(failed.reason)
              : '';
          this.draw();
        }
      }
    } catch (error) {
      if (generation === this.generation) {
        this.error = reason(error);
        this.draw();
      }
    }
  }
  private drawHistory() {
    renderChatHistory(this.list, {
      items: this.summaries,
      selectedId: this.currentId,
      onOpen: id => void this.open(id),
      failed: this.historyFailed,
      onRetry: () => void this.refreshHistory(),
      onRename: (id, title) => this.renameConversation(id, title),
      onDelete: id => this.deleteConversation(id),
      records:
        this.formalization && !this.formalizations.some(item => item.id === this.formalization!.id)
          ? [...this.formalizations, this.formalization]
          : this.formalizations,
      runs: this.run
        ? [...(this.options.runs?.() ?? []).filter(run => run.id !== this.run!.id), this.run]
        : this.options.runs?.(),
      recordLimit: this.capabilities?.limits.recordsPerOwner ?? webFormalizationLimits.recordsPerOwner,
      onRefreshRecords: () => void this.loadCapabilities(),
      onDeleteRecord: id => this.deleteRecord(id),
    });
  }
  private async renameConversation(id: string, title: string) {
    const owner = this.ownerRevision;
    try {
      const { conversation } = await this.options.request<{ conversation: WebConversation }>(
        `/api/conversations/${encodeURIComponent(id)}`,
        { method: 'PATCH', body: JSON.stringify({ title }) },
      );
      if (owner !== this.ownerRevision) return;
      this.historyRevision++;
      this.summaries = this.summaries.map(item =>
        item.id === id ? { ...item, title: conversation.title, updatedAt: conversation.updatedAt } : item,
      );
      if (this.currentId === id && this.conversation)
        this.setConversation({ ...this.conversation, title: conversation.title });
      else this.recentConversations.delete(id);
      this.drawHistory();
    } catch (error) {
      if (owner === this.ownerRevision) throw new Error(reason(error));
    }
  }
  private async deleteConversation(id: string) {
    const owner = this.ownerRevision;
    try {
      try {
        await this.options.request(`/api/conversations/${encodeURIComponent(id)}`, { method: 'DELETE' });
      } catch (error) {
        if (owner !== this.ownerRevision) return;
        // A lost DELETE response is resolved by reading the list before offering another action.
        const { conversations } = await this.options.request<{ conversations: WebConversationSummary[] }>(
          '/api/conversations',
        );
        if (owner !== this.ownerRevision) return;
        this.summaries = conversations;
        if (conversations.some(item => item.id === id)) throw error;
      }
      if (owner !== this.ownerRevision) return;
      this.historyRevision++;
      this.summaries = this.summaries.filter(item => item.id !== id);
      this.recentConversations.delete(id);
      if (this.currentId === id) {
        this.home(false);
        this.options.onNavigate('', 'replace');
        this.options.onSelection();
      }
      this.drafts.delete(id);
      this.quotedDrafts.delete(id);
      this.draftPositions.delete(id);
      this.draftPositions.delete(`${id}.guidance`);
      this.unsavedDrafts.delete(id);
      try {
        sessionStorage.removeItem(`theorem-os.chat-draft.${this.options.draftScope}.${id}`);
        sessionStorage.removeItem(`theorem-os.chat-draft.${this.options.draftScope}.${id}.quotes`);
        sessionStorage.removeItem(`theorem-os.chat-draft.${this.options.draftScope}.${id}.position`);
        sessionStorage.removeItem(`theorem-os.chat-draft.${this.options.draftScope}.${id}.guidance.position`);
        sessionStorage.removeItem(`theorem-os.chat-reading.${this.options.draftScope}.${id}`);
      } catch {
        /* Server deletion does not depend on browser storage. */
      }
      this.drawHistory();
    } catch (error) {
      if (owner === this.ownerRevision) throw new Error(reason(error));
    }
  }
  private async deleteRecord(id: string) {
    const owner = this.ownerRevision;
    try {
      try {
        await this.options.request(`/api/formalizations/${encodeURIComponent(id)}`, { method: 'DELETE' });
      } catch (error) {
        if (owner !== this.ownerRevision) return;
        const { formalizations } = await this.options.request<{ formalizations: WebFormalization[] }>(
          '/api/formalizations',
        );
        if (owner !== this.ownerRevision) return;
        this.formalizations = formalizations;
        if (formalizations.some(item => item.id === id)) throw error;
      }
      if (owner !== this.ownerRevision) return;
      this.capabilitiesRevision++;
      this.formalizations = this.formalizations.filter(item => item.id !== id);
      if (this.formalization?.id === id) {
        this.formalization = undefined;
        this.draw();
      }
      this.drawHistory();
    } catch (error) {
      if (owner === this.ownerRevision) throw new Error(reason(error));
    }
  }
  private openRecords() {
    this.options.onHistory();
    const details = this.list.querySelector<HTMLDetailsElement>('#chat-problem-records');
    if (details) {
      details.open = true;
      details.querySelector<HTMLElement>('summary')?.focus();
      details.scrollIntoView({ block: 'nearest' });
    }
  }
  private useExample(id: string) {
    const example = researchExamples.find(item => item.id === id);
    if (example) {
      this.keepOriginal();
      if (!this.submissionIdentity.unresolved) this.environment = webTaskEnvironment;
      this.fillOriginal(locale === 'en' ? example.originalEn : example.original);
    }
  }
  private refreshGuidanceFeedback(force = false) {
    const runId = this.run?.id;
    if (
      !runId ||
      this.options.isSample(this.run!) ||
      !this.conversation?.messages.some(message => message.guidance?.runId === runId)
    )
      return;
    if (
      this.guidanceFeedback.runId === runId &&
      (this.guidanceFeedback.loading || (!force && Date.now() - this.guidanceFeedback.readAt < 12_000))
    )
      return;
    const owner = this.ownerRevision;
    const state: typeof this.guidanceFeedback = {
      runId,
      records: this.guidanceFeedback.runId === runId ? this.guidanceFeedback.records : [],
      loading: true,
      error: '',
      readAt: Date.now(),
    };
    this.guidanceFeedback = state;
    void loadRunGuidanceFeedback(runId, this.options.request)
      .then(records => {
        if (owner === this.ownerRevision && this.guidanceFeedback === state) state.records = records;
      })
      .catch(error => {
        if (owner === this.ownerRevision && this.guidanceFeedback === state) state.error = reason(error);
      })
      .finally(() => {
        if (owner === this.ownerRevision && this.guidanceFeedback === state) {
          state.loading = false;
          this.draw();
        }
      });
  }
  /** One more frame at most: a store notifies once per page it reads, and a keystroke redraws on top of that. */
  private redraw() {
    if (this.liveFrame) return;
    this.liveFrame = true;
    requestAnimationFrame(() => {
      this.liveFrame = false;
      this.draw();
    });
  }
  /**
   * The task's solving process, rebuilt only when something it reads changed: the run and its events, what the Agents
   * and the formalization did, the selected task's routes. A sample builds its read-only process from the embedded
   * run and run.events, without polling the server for formalization or Agent activity.
   */
  private solve():
    | {
        process: SolveProcess;
        loading?: boolean;
        failed?: boolean;
        wide: boolean;
        time: (at: string) => string;
        onRetry?(): void;
        onCheck?(id: string): void;
      }
    | undefined {
    const item = this.formalization ?? this.seed,
      run = this.run,
      sample = run && this.options.isSample(run);
    if (!item && !run) return;
    const agents = this.options.agentActivity,
      roles = this.options.formalizationActivity;
    // Reads what is not read yet; a running task also asks for its newest actions now and then, off the fast poll.
    const poll = run?.status === 'running' && Date.now() - this.lastActionPoll >= 3_000;
    if (item && !sample) roles.sync(item);
    if (run && !sample) {
      if (poll) this.lastActionPoll = Date.now();
      agents.sync(run, poll);
    }
    const state = item ? roles.state(item.id) : undefined,
      activity = item && !sample ? roles.activity(item.id) : [];
    const records = run && !sample ? agents.records(run) : { events: run?.events ?? [], actions: [] };
    const agentState = run && !sample ? agents.state(run.id) : undefined;
    const routes =
      run && !sample
        ? agents.routes(run, run.observation?.inspection.workers.find(worker => worker.role === 'Lead')?.id)
        : [];
    const key = JSON.stringify([
      run?.id,
      run?.status,
      run?.updatedAt,
      records.events.length,
      records.events.at(-1)?.sequence ?? 0,
      records.actions.length,
      agentState?.version ?? 0,
      run?.observation?.sequence,
      run?.observation?.snapshot?.stateDigest,
      routes.map(route => `${route.workerId}:${route.steps.length}`).join(','),
      item?.id,
      item?.status,
      item?.updatedAt,
      item?.activity?.count ?? 0,
      activity.length,
      state?.version ?? 0,
    ]);
    if (this.solveCache?.key !== key)
      this.solveCache = {
        key,
        process: buildSolveProcess({
          ...(item ? { formalization: item } : {}),
          ...(activity.length ? { activity } : {}),
          ...(state ? { activityDropped: state.dropped } : {}),
          ...(run
            ? { run, events: records.events, ...(!sample ? { routes, actionsDropped: agentState?.dropped ?? 0 } : {}) }
            : {}),
        }),
      };
    const process = this.solveCache.process;
    const onRetry = () => {
      if (item && state?.failed) roles.retry(item);
      if (run && !sample && agents.state(run.id).failed) agents.retry(run);
      this.draw();
    };
    return {
      process,
      wide: this.wide.matches,
      time: clockTime,
      onRetry,
      ...(state?.loading || (run && !sample && agents.state(run.id).loading) ? { loading: true } : {}),
      ...(state?.failed || (run && !sample && agents.state(run.id).failed) ? { failed: true } : {}),
      onCheck: (id: string) => this.openCheck(process, id),
    };
  }
  private draw() {
    this.refreshGuidanceFeedback();
    const pending = Boolean(
      this.conversation?.messages.some(message => message.kind === 'text' && message.status === 'pending'),
    );
    const activeRun = !!this.run && ['queued', 'running'].includes(this.run.status) && !this.options.isSample(this.run);
    const canEditPlan = activeRun && this.run?.coordination === 'cooperative' && this.run.workers > 1;
    const canDecide = canEditPlan || (activeRun && Boolean(this.run?.nativeTeamCapacity && this.run.planApproval));
    const showGuidance = canEditPlan && !!this.conversation;
    const canGuide = showGuidance && this.run?.status === 'running' && !!this.run.observation?.plan;
    const guidance = this.activeGuidance,
      taskRef = guidance?.taskRef;
    const task = this.run?.observation?.inspection.tasks.find(item => item.id === taskRef?.id);
    const staleTarget = !!taskRef && task?.version !== taskRef.version;
    const guidanceRunChanged = !!guidance && guidance.runId !== this.run?.id;
    const pendingGuidance = this.pendingGuidance,
      conversation = this.conversation;
    const recoverableGuidance =
      pendingGuidance &&
      conversation?.runId === pendingGuidance.runId &&
      !this.guidanceMessage(conversation, pendingGuidance);
    const unresolvedGuidance =
      !!pendingGuidance ||
      conversation?.messages.some(
        message => message.guidance && message.guidance.runId === conversation.runId && message.status === 'pending',
      );
    const newProblem = !this.currentId && !this.conversation && !this.run;
    const editedSubmission =
      newProblem && !!this.seed && withLibraryReferences(this.draft, this.references, locale) !== this.seed.original;
    const pendingSubmission = newProblem && this.submissionIdentity.unresolved;
    if (newProblem && !this.seed && !pendingSubmission) this.environment = webTaskEnvironment;
    const busyFormalization =
      newProblem &&
      !this.seed &&
      !pendingSubmission &&
      !!this.capabilities &&
      this.formalizations.filter(item => running(item)).length >= this.capabilities.limits.perOwner;
    const solveAvailable = this.capabilities?.solveAvailable ?? this.capabilities?.available;
    const unavailable = newProblem && !pendingSubmission && solveAvailable === false;
    document.body.dataset.chatEmpty = String(newProblem && !this.loading && !this.seed);
    const solve = this.solve();
    const formalization = this.formalization ?? this.seed;
    const mathematics = solve
      ? chatMathematics(this.run, formalization ? this.options.formalizationActivity.activity(formalization.id) : [])
      : undefined;
    const answer = this.answers.sync(this.run);
    // Simple reading keeps the conversation until the reader opens a workspace. Detailed reading opens an active
    // task's workspace once on a wide screen; closing it or choosing another panel remains the reader's choice.
    if (
      detailLevel() === 'full' &&
      solve?.process.active &&
      (solve.process.state === 'formalizing' || solve.process.state === 'proving') &&
      solve.wide &&
      !this.liveShown.has(solve.process.key) &&
      !document.body.dataset.chatArtifact &&
      document.body.dataset.outputOpen !== 'true'
    ) {
      this.liveShown.add(solve.process.key);
      queueMicrotask(() => {
        if (detailLevel() !== 'full' || this.solve()?.process.key !== solve.process.key) return;
        this.options.onArtifact('live', undefined, true);
        // The workspace narrows the composer and rewraps a long draft: its saved editing position belongs to this layout.
        this.restoreDraftPosition(this.editorDraftId);
      });
    }
    const home = {
      onFirstExample: () => this.useExample('add-zero'),
      ...(this.options.session()?.sample ? { onSample: this.options.onSample } : {}),
      onConfigure: () => {
        const settings = this.composer.querySelector<HTMLDetailsElement>('#chat-model-settings');
        if (settings) settings.open = true;
        this.composer.querySelector<HTMLSelectElement>('#formalize-provider')?.focus();
      },
      startGuide: {
        onTemplate: () => this.fillOriginal(this.draft.trim() ? this.draft : statementTemplate()),
        onLean: this.options.onLean,
        ready:
          !!this.activeModel().trim() &&
          (!this.options.keyRequired(this.activeProviderId()) || !!this.activeKey.trim()),
      },
      overview: {
        owner: this.options.draftScope,
        runs: this.options.runs(),
        conversations: this.summaries,
        formalizations: this.formalizations,
        request: this.options.request,
        onOpenRun: this.options.onOpenRun,
        onOpenConversation: (id: string) => void this.open(id),
      },
    };
    renderChatThread(this.thread, {
      conversation: conversation ?? this.recentConversations.get(this.currentId)?.conversation,
      run: this.run,
      formalization: this.formalization ?? this.seed,
      sample: !!this.run && this.options.isSample(this.run),
      missingTask:
        !!this.conversation &&
        !this.loading &&
        !this.submitting &&
        !this.taskRead &&
        !this.readError &&
        !this.taskReadError &&
        !this.formalization &&
        !this.run,
      loading: this.loading,
      error: this.error || this.readError || this.taskReadError,
      ...(solve ? { solve } : {}),
      mathematics,
      answer,
      onAnswerRetry: () => this.answers.refresh(this.run),
      onAnswerTarget: target => {
        if (this.run) this.answers.select(this.run.id, target);
      },
      ...(this.conversation && (!this.run || !this.options.isSample(this.run))
        ? {
            onAnswerQuestion: (text: string) => {
              this.leaveGuidance();
              this.draft += `${this.draft ? '\n\n' : ''}${text}`;
              this.rememberDraft();
              this.draw();
              this.focus();
            },
          }
        : {}),
      onConfigure: home.onConfigure,
      onFirstExample: () => this.useExample('add-zero'),
      ...(this.options.session()?.sample ? { onSample: this.options.onSample } : {}),
      ...(this.error === t('形式化记录已满，请先删除不需要的记录。')
        ? { onManageRecords: () => this.openRecords() }
        : {}),
      onArtifact: (kind, target, auto) => {
        this.reading.capture();
        this.drawOriginal();
        this.options.onArtifact(kind, target, auto);
      },
      onOpenLivePlan: () => this.openLivePlan(),
      ...(this.run && !this.options.isSample(this.run)
        ? {
            onShare: () => this.options.onShare(this.run!),
            recovery: {
              steps: nextSteps(this.run, summarizeGoals(this.run)),
              limits: this.options.session()?.limits,
              onAction: (action: string, button: HTMLButtonElement) =>
                this.options.onRecover(this.run!, action, button),
            },
          }
        : {}),
      ...(canGuide ? { onGuidance: (text?: string, taskId?: string) => this.beginGuidance(text, taskId) } : {}),
      ...(canDecide
        ? {
            planDecision: {
              approval: this.options.planApproval(this.run!),
              connected: this.options.connected(),
              onReview: () => this.options.onPlan(this.run!, false),
              ...(canEditPlan ? { onEdit: () => this.options.onPlan(this.run!, true) } : {}),
              onApprove: () => this.options.onApprovePlan(this.run!),
            },
          }
        : {}),
      ...(this.conversation &&
      !this.loading &&
      !this.submitting &&
      !guidance &&
      !(this.run && this.options.isSample(this.run))
        ? { onQuestion: (entry: ThinkingStep) => this.questionStep(entry) }
        : {}),
      ...(conversation
        ? {
            onGuidanceReceipt: (message: WebConversationMessage) => this.recoverGuidance(message),
            onWithdrawGuidance: (message: WebConversationMessage) => void this.withdrawGuidance(message),
          }
        : {}),
      withdrawingGuidance: [...this.withdrawing],
      withdrawalNotes: Object.fromEntries(this.withdrawalNotes),
      guidanceFeedback: {
        ...this.guidanceFeedback,
        records: this.guidanceFeedback.runId === this.run?.id ? this.guidanceFeedback.records : [],
        onRetry: () => {
          this.refreshGuidanceFeedback(true);
          this.draw();
        },
      },
      ...(this.formalization?.humanReview && this.formalization.status === 'review'
        ? { onConfirmStatement: () => void this.startResearch(true), startingResearch: this.startingResearch }
        : {}),
      ...(this.formalization?.status === 'confirmed' &&
      !this.formalization.runId &&
      (this.formalization.humanReview || this.formalization.researchError)
        ? { onStartResearch: () => void this.startResearch(), startingResearch: this.startingResearch }
        : {}),
      ...(running(this.formalization) || (running(this.run) && !this.options.isSample(this.run!))
        ? { onCancelTask: () => void this.cancelTask() }
        : {}),
      onEditProblem:
        this.currentId && !conversation
          ? undefined
          : () => {
              const original =
                this.formalization?.original ??
                this.run?.formalization?.original ??
                this.conversation?.messages.find(message => message.role === 'user')?.text ??
                '';
              const id = this.conversation?.id ?? this.formalization?.id ?? this.run?.id;
              if (id) this.openEditedProblem(id, original);
            },
      onRetry: editedSubmission
        ? undefined
        : () => {
            if (!this.error && this.readError) {
              this.lastListRefresh = 0;
              void this.refresh();
            } else if (!this.error && this.taskReadError) void this.loadTask(this.generation);
            else if (this.pendingGuidance && this.guidanceErrorId === this.pendingGuidance.input.id)
              void this.sendGuidance(this.pendingGuidance);
            else if (this.pendingMessage && this.conversation) void this.submit(this.pendingMessage.text);
            else if (this.currentId && !this.conversation) void this.open(this.currentId, 'replace');
            else if (this.run && !this.conversation) {
              const run = this.run;
              this.attachRunId = '';
              void this.openRun(run);
            } else if (this.seed) void this.submit(this.seed.original);
            else if (!this.conversation && !this.run && this.submissionIdentity.unresolved) void this.submit();
            else {
              this.lastListRefresh = 0;
              void this.refresh();
            }
          },
      onRetryAnswer:
        !conversation || this.awaitingDiscussionModel
          ? undefined
          : last => {
              const question = this.conversation?.messages.find(message => message.id === last.replyTo);
              if (question) void this.submit(question.text);
            },
    });
    const quotedBlocks = this.draftQuoteBlocks();
    renderChatComposer(this.composer, {
      ...(newProblem && !this.loading && !this.seed ? { home } : {}),
      ...(this.unsavedDrafts.has(this.draftId)
        ? {
            draftPersistence: {
              retry: () => {
                this.rememberDraft();
                this.draw();
              },
              download: () => this.downloadDraft(),
            },
          }
        : {}),
      ...(newProblem && this.originalBackup ? { originalRecovery: () => this.recoverOriginal() } : {}),
      ...(newProblem && this.options.onRestoreProblemDraft && this.options.session()
        ? {
            problemDrafts: {
              owner: this.options.session()!.draftOwner ?? this.options.draftScope,
              account: Boolean(this.options.session()!.account),
              value: this.problemDraft(),
              locked: this.submitting || Boolean(this.seed || this.submissionIdentity.unresolved),
              request: this.options.request,
              target: this.options.problemDraftTarget?.(),
              onRestore: this.options.onRestoreProblemDraft,
            },
          }
        : {}),
      input: this.editorText,
      onInput: value => {
        if (guidance) this.guidanceDraft = { ...guidance, text: value };
        else this.draft = value;
        this.rememberDraft();
        this.draw();
      },
      ...(!guidance && quotedBlocks.length
        ? { quote: { count: quotedBlocks.length, onUndo: () => this.undoStepQuote() } }
        : {}),
      references: guidance ? (guidance.references ?? []) : this.references,
      onRemoveReference: id => {
        if (guidance)
          this.guidanceDraft = {
            ...guidance,
            references: (guidance.references ?? []).filter(item => libraryReferenceId(item) !== id),
          };
        else this.references = this.references.filter(item => libraryReferenceId(item) !== id);
        this.rememberDraft();
        this.draw();
        this.focus();
      },
      ...(this.editedProblem
        ? {
            editedProblem: {
              research: this.editedProblem.startsWith('research-'),
              onReturnHome: () => {
                this.home(false);
                this.options.onNavigate('', 'push');
                this.options.onSelection();
                this.focus();
              },
            },
          }
        : {}),
      onSubmit: () => void this.submit(),
      onStop: () => void this.stop(),
      pending: pending && !guidance,
      submitting: this.submitting,
      disabled:
        this.loading ||
        Boolean(this.run && this.options.isSample(this.run)) ||
        Boolean(this.currentId && !this.conversation) ||
        this.awaitingDiscussionModel ||
        editedSubmission ||
        (!guidance && !pendingSubmission && !this.pendingMessage && Boolean(this.options.session()?.maintenance)) ||
        (newProblem && ((!solveAvailable && !pendingSubmission) || busyFormalization)) ||
        (!!guidance &&
          (!canGuide || !this.run?.observation || guidanceRunChanged || staleTarget || !!unresolvedGuidance)),
      hasConversation: Boolean(this.currentId || this.conversation),
      newProblem,
      environment: this.environment,
      effort: this.run?.effort ?? this.formalization?.effort ?? this.effort,
      apiKey: this.apiKey,
      ...(editedSubmission
        ? {
            submissionRecovery: {
              busy: this.submitting,
              onRecover: () => void this.submit(this.seed!.original),
              onPrepareEdited: () => void this.submit(this.seed!.original, true),
            },
          }
        : {}),
      participation: this.requestedParticipation(),
      guidedAvailable: this.guidedAvailable(),
      participationLocked: Boolean(this.seed || this.submissionIdentity.unresolved || this.run),
      onParticipation: value => {
        this.participation = value;
        this.rememberDraft();
        this.draw();
      },
      keyRequired:
        guidance || pendingSubmission || this.pendingMessage || this.tabKey
          ? false
          : this.options.keyRequired(this.activeProviderId()),
      ...(this.tabKeyProvider
        ? {
            tabKeyMemory: {
              remembered: Boolean(this.tabKey),
              notice: this.keyNotice,
              onChange: (remember: boolean) => {
                this.keyNotice = '';
                this.setRememberedKey(remember);
                this.clearConnection();
                this.draw();
              },
            },
          }
        : {}),
      providers: this.providers(),
      providerId: this.activeProviderId(),
      model: this.activeModel(),
      onProvider: value => {
        this.providerId = value;
        this.model = this.providers().find(item => item.id === value)?.defaultModel ?? '';
        this.participation = this.requestedParticipation();
        this.apiKey = '';
        this.keyNotice = '';
        this.clearConnection();
        this.rememberDraft();
        this.draw();
      },
      onModel: value => {
        this.model = value;
        this.clearConnection();
        this.rememberDraft();
        this.draw();
      },
      quota: this.options.session()?.quota,
      cost: {
        owner: this.options.session()?.draftOwner ?? 'anonymous',
        account: Boolean(this.options.session()?.account),
        request: this.options.request,
      },
      budgets: this.budgets,
      budgetLimits: {
        maxRunSeconds: this.capabilities?.limits.maxRunSeconds ?? 1800,
        maxTotalTokens: this.capabilities?.limits.maxTotalTokens || 2_000_000,
        research: {
          maxRunSeconds: this.options.session()?.limits.maxRunSeconds ?? 900,
          maxTurns: this.options.session()?.limits.maxTurns ?? 20,
          maxTotalTokens: this.options.session()?.limits.maxTotalTokens ?? 100_000_000,
        },
      },
      onBudget: (stage, field, value) => {
        if (stage === 'research')
          this.budgets = { ...this.budgets, research: { ...this.budgets.research, [field]: value } };
        else if (field !== 'maxTurns') this.budgets = { ...this.budgets, [field]: value };
        this.rememberDraft();
        this.draw();
      },
      checkingConnection: this.checkingConnection,
      connection: this.connection,
      onCheckConnection: () => void this.checkConnection(),
      ...(this.options.session()?.account?.keyVault
        ? {
            keyManagement: {
              busy: this.keyBusy,
              ending: this.options
                .session()
                ?.account?.savedKeys?.find(key => key.providerId === this.activeProviderId())?.ending,
              notice: this.keyNotice,
              onSave: () => void this.manageKey('PUT'),
              onDelete: () => void this.manageKey('DELETE'),
            },
          }
        : {}),
      ...(showGuidance ? { guidanceAction: { ready: canGuide, onOpen: () => this.beginGuidance() } } : {}),
      ...(recoverableGuidance && !this.loading
        ? { guidanceRecovery: () => void this.sendGuidance(pendingGuidance) }
        : {}),
      ...(guidance
        ? {
            guidance: {
              target: taskRef?.id ?? '',
              targets: (this.run?.observation?.inspection.tasks ?? []).map(item => ({
                id: item.id,
                label: item.theorem || item.objective || item.id,
              })),
              onTarget: (id: string) => {
                this.selectGuidanceTarget(id);
                this.rememberDraft();
                this.draw();
              },
              onCancel: () => {
                this.leaveGuidance();
                this.rememberDraft();
                this.draw();
                this.focus();
              },
              ...(staleTarget && task
                ? {
                    onConfirmTarget: () => {
                      this.selectGuidanceTarget(task.id);
                      this.error = '';
                      this.rememberDraft();
                      this.draw();
                    },
                  }
                : {}),
            },
          }
        : {}),
      sendStatus: guidance
        ? recoverableGuidance
          ? undefined
          : unresolvedGuidance
            ? t('先核对上一条研究指导的回执。')
            : guidanceRunChanged
              ? t('指导关联的研究已变化，请重新选择指导对象。')
              : staleTarget
                ? t('任务版本已变化，请核对指导内容，再确认当前任务版本。')
                : !canGuide
                  ? t('运行尚未开始或已结束，暂时无法发送指导。')
                  : !this.run?.observation
                    ? t('正在等待当前运行的观察记录，收到后即可发送。')
                    : undefined
        : this.pendingMessage
          ? t('上一条问题的发送结果尚未确认，重试会先核对原问题；新输入会保留。')
          : this.options.session()?.maintenance
            ? t('工作台正在维护，暂不开始新任务或回答；已有记录仍可查看和下载。')
            : busyFormalization
              ? t('当前账号的形式化队列已满，输入内容会保留。')
              : unavailable
                ? this.capabilities?.reason === 'provider'
                  ? t('当前服务未配置自然语言解题的模型，请联系管理员；也可切换到 Lean 输入。')
                  : this.capabilities?.available && this.capabilities.solveAvailable === false
                    ? t('当前运行镜像未安装原生团队后端。')
                    : this.options.session()?.runtime.ready
                      ? t('当前服务暂不支持自然语言解题，可切换到 Lean 输入。')
                      : // The notice at the top already names the runtime problem and offers a retry.
                        undefined
                : newProblem && !this.capabilities
                  ? t('正在连接…')
                  : // A running proof that takes no guidance says so, so a message here is not mistaken for an instruction to the Agent.
                    this.conversation &&
                      this.run?.status === 'running' &&
                      !showGuidance &&
                      !canDecide &&
                      !this.options.isSample(this.run)
                    ? t('这里发送的是讨论，不会调整正在进行的解题。')
                    : undefined,
      onEnvironment: () => {
        if (!this.submissionIdentity.unresolved && !this.seed && !this.conversation && !this.run)
          this.environment = webTaskEnvironment;
        this.rememberDraft();
        this.draw();
      },
      onEffort: value => {
        this.effort = value;
        this.researchEffort = value;
        this.rememberDraft();
        this.draw();
      },
      onKey: value => {
        const remembered = this.tabKey;
        this.apiKey = value;
        this.keyNotice = '';
        if (remembered) this.setRememberedKey(Boolean(value.trim()));
        this.clearConnection();
        this.draw();
      },
      onExample: id => this.useExample(id),
      onLean: this.options.onLean,
    });
    const draftId = this.editorDraftId;
    if (this.renderedDraftId !== draftId) {
      this.renderedDraftId = draftId;
      this.restoreDraftPosition(draftId);
    }
    this.reading.rendered();
    this.drawHistory();
    this.drawOriginal();
    this.drawLive(solve, {
      guide: canGuide && !unresolvedGuidance,
      edit:
        canEditPlan &&
        !!this.run?.observation?.plan &&
        this.options.connected() &&
        !this.options.planApproval(this.run!)?.busy &&
        !this.options.planApproval(this.run!)?.revising,
    });
  }
  private drawOriginal() {
    renderChatOriginal(this.originalPanel, { formalization: this.formalization, run: this.run });
  }
  /** The panel beside the conversation; it keeps the process it was last drawn with while the task did not change. */
  private drawLive(solve: ReturnType<ChatSession['solve']>, can: { guide: boolean; edit: boolean }) {
    const process = solve?.process,
      run = this.run,
      formalization = this.formalization ?? this.seed;
    if (!this.liveRenderer) {
      if (!process) {
        this.livePanel.replaceChildren();
        return;
      }
      if (!this.liveLoading) {
        const loading = document.createElement('p');
        loading.className = 'live-empty';
        loading.setAttribute('role', 'status');
        loading.textContent = t('正在连接…');
        this.livePanel.replaceChildren(loading);
        this.liveLoading = import('./runViews')
          .then(views => {
            this.livePanel.replaceChildren();
            this.liveRenderer = views.renderLiveWorkspace;
            this.draw();
          })
          .catch(error => {
            const notice = document.createElement('p');
            notice.className = 'inline-error';
            notice.setAttribute('role', 'alert');
            notice.textContent = reason(error);
            const retry = document.createElement('button');
            retry.type = 'button';
            retry.className = 'button';
            retry.textContent = t('重试');
            retry.addEventListener('click', () => location.reload());
            this.livePanel.replaceChildren(notice, retry);
          });
      }
      return;
    }
    this.liveRenderer(this.livePanel, {
      process,
      time: clockTime,
      onSelect: id => this.selectCheck(process, id),
      ...(formalization ? { formalization } : {}),
      ...(run ? { run } : {}),
      ...(this.formalization || run?.formalization ? { onOriginal: () => this.options.onArtifact('original') } : {}),
      ...(run && !this.options.isSample(run)
        ? {
            onRoadmap: () => this.options.onArtifact('roadmap'),
            onTask: (taskId: string) => this.options.onArtifact('roadmap', { taskId }),
          }
        : {}),
      // A narrow screen shows the workspace in place of the conversation: guiding a task returns to the composer.
      ...(can.guide
        ? {
            onGuide: (taskId: string) => {
              if (!this.wide.matches) document.querySelector<HTMLElement>('#close-research-output')?.click();
              else if (document.body.dataset.resultsExpanded === 'true')
                document.querySelector<HTMLElement>('#expand-research-output')?.click();
              this.beginGuidance(undefined, taskId);
            },
          }
        : {}),
      ...(can.edit && run ? { onEditPlan: () => this.options.onPlan(run, true) } : {}),
      ...(process && this.liveSelected.has(process.key) ? { selected: this.liveSelected.get(process.key)! } : {}),
    });
  }
  private selectCheck(process: SolveProcess | undefined, id: string | undefined) {
    if (process) {
      if (id) this.liveSelected.set(process.key, id);
      else this.liveSelected.delete(process.key);
    }
    this.draw();
  }
  /** The conversation's progress link opens the plan even if the workspace last showed a Lean file. */
  private openLivePlan() {
    const process = this.solve()?.process;
    if (!process) return;
    this.reading.capture();
    this.options.onArtifact('live');
    this.draw();
    const show = () => this.livePanel.querySelector<HTMLButtonElement>('[data-live-tab="plan"]')?.click();
    if (this.liveRenderer) show();
    else
      void this.liveLoading?.then(() => {
        if (this.solve()?.process.key === process.key) show();
      });
  }
  /** A row's Lean check opens beside the conversation, reading from where the reader was. */
  private openCheck(process: SolveProcess, id: string) {
    this.liveSelected.set(process.key, id);
    if (document.body.dataset.chatArtifact !== 'live') {
      this.reading.capture();
      this.options.onArtifact('live');
    }
    this.draw();
  }
}
