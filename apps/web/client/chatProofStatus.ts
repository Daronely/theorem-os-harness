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
type Status = {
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
type Runtime = {
  chat_proof_status(
    run: WebRun | undefined,
    item: WebFormalization | undefined,
    options: Options,
    translate: typeof t,
    runLabel: (state: 'active' | 'stopped') => string,
    runDescription: () => string,
  ): Status;
};
let runtime: Runtime | undefined;

export function setChatProofStatusRuntime(module: Runtime) {
  runtime = module;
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
