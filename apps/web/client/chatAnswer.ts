import type {
  WebExplanation,
  WebExplanationDocument,
  WebExplanationLanguage,
  WebExplanationOverview,
  WebExplanationSection,
  WebRun,
} from '../shared';
import { t } from '../i18n';
import { normalizeExplanationNotation } from './readableExplanation';

export type ChatAnswer = {
  runId: string;
  target: string;
  loading: boolean;
  overview?: WebExplanationOverview;
  explanation?: WebExplanation;
  document?: WebExplanationDocument;
  error?: string;
  targetTitles?: Record<string, string>;
};
type Request = <T>(url: string) => Promise<T>;

type NativeChatAnswers = {
  clear(): void;
  generating(runId?: string): boolean;
  sync(run?: WebRun): ChatAnswer | undefined;
  refresh(run?: WebRun): void;
  select(runId: string, target: string): void;
};

type AnswerRuntime = {
  ChatAnswers: new (
    request: Request,
    language: WebExplanationLanguage,
    changed: () => void,
    translate: typeof t,
  ) => NativeChatAnswers;
  chat_explanation_step(
    section: WebExplanationSection,
    index: number,
    source: string,
    language: WebExplanationLanguage,
    statement: string,
    displayedStep?: string,
  ): string;
};
let runtime: AnswerRuntime | undefined;

export function setChatAnswerRuntime(module: AnswerRuntime) {
  runtime = module;
}

export function explanationStepQuestion(
  section: WebExplanationSection,
  index: number,
  source: string,
  language: WebExplanationLanguage,
  displayedStep?: string,
): string {
  if (!section.steps[index]) return '';
  return (
    runtime?.chat_explanation_step(
      section,
      index,
      source,
      language,
      normalizeExplanationNotation(section.statement),
      displayedStep,
    ) ?? ''
  );
}

export class ChatAnswers {
  private instance?: NativeChatAnswers;
  constructor(
    private readonly request: Request,
    private readonly language: WebExplanationLanguage,
    private readonly changed: () => void,
  ) {}

  private native() {
    if (!this.instance && runtime)
      this.instance = new runtime.ChatAnswers(this.request, this.language, this.changed, t);
    return this.instance;
  }

  clear() {
    this.instance?.clear();
  }

  generating(runId?: string) {
    return this.instance?.generating(runId) ?? false;
  }

  sync(run?: WebRun) {
    return this.native()?.sync(run);
  }

  refresh(run?: WebRun) {
    this.native()?.refresh(run);
  }

  select(runId: string, target: string) {
    this.instance?.select(runId, target);
  }
}
