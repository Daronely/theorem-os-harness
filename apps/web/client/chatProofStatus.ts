import type { WebFormalization } from '../formalizationTypes';
import { t } from '../i18n';
import { resultDescription, runProgress, stoppedLabel } from '../presentation';
import type { WebRun } from '../shared';

type Options = {
  simple: boolean;
  statementDecision: boolean;
  missingTask?: boolean;
  formalProgress?: { revising: boolean; description: string };
};
export type ChatProofStatus = {
  active: boolean;
  proofActive: boolean;
  accepted: boolean;
  reviewed: boolean;
  failed: boolean;
  title: string;
  icon: 'circle-check' | 'circle-alert' | 'clock-3' | 'file-code-2' | 'square';
  description: string;
  showDescription: boolean;
  detailedAcceptance: boolean;
  confirmation: string;
  failureCode: string;
  originalInFailure: boolean;
  queue: string;
  background: string;
  verdict: string;
};
export type ProofActionGroup = 'accepted' | 'details' | 'plan' | 'reports';
type Runtime = {
  chat_proof_status(
    run: WebRun | undefined,
    item: WebFormalization | undefined,
    options: Options,
    translate: typeof t,
    runLabel: (state: 'active' | 'stopped') => string,
    runDescription: () => string,
  ): ChatProofStatus;
  ChatProofStatusView: new (
    root: HTMLElement,
    translate: typeof t,
  ) => {
    update(status: ChatProofStatus, showStop: boolean): void;
    free(): void;
  };
  ChatProofMetaView: new (
    root: HTMLElement,
    translate: typeof t,
  ) => {
    update(
      process: import('./solveProcess').SolveProcess,
      tokenLabel: string | undefined,
      live: boolean,
      stop: boolean,
    ): void;
    free(): void;
  };
  ChatProofActionsView: new (root: HTMLElement) => {
    draw(html: string): void;
    free(): void;
  };
  chat_proof_actions(
    kind: ProofActionGroup,
    status: ChatProofStatus,
    props: import('./ui/ChatWorkspace').ChatThreadProps,
    english: boolean,
    translate: typeof t,
  ): string;
  chat_proof_activity(process: import('./solveProcess').SolveProcess): boolean;
};
let runtime: Runtime | undefined;

export function setChatProofStatusRuntime(module: Runtime) {
  runtime = module;
}

export function chatProofStatusRuntime() {
  return runtime;
}

export function chatProofStatus(run: WebRun | undefined, item: WebFormalization | undefined, options: Options) {
  return runtime?.chat_proof_status(
    run,
    item,
    options,
    t,
    state => (run ? (state === 'active' ? runProgress(run).phaseLabel : stoppedLabel(run)) : ''),
    () => (run ? resultDescription(run) : ''),
  );
}
