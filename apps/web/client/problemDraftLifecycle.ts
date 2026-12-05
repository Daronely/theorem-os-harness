import type { ProblemDraftValue } from '../problemDraftTypes';
import type { ResearchDraftSubmission } from '../researchPersonalTypes';

export type ProblemDraftRequest = <T>(url: string, init?: RequestInit) => Promise<T>;
export type ProblemDraftBinding = {
  draftKey: string;
  revision: number;
  title: string;
  draftId?: string;
  versionId?: string;
  savedSignature?: string;
};
export const problemDraftApi = '/api/research/personal/drafts';
type Mode = ProblemDraftValue['mode'];
type Submission = Pick<ResearchDraftSubmission, 'kind' | 'id'>;
export type ProblemDraftSubmissionSnapshot = { owner: string; binding: ProblemDraftBinding; value: ProblemDraftValue };

type Lifecycle = {
  clear_memory(): void;
  signature(value: ProblemDraftValue, title: string): string;
  read_binding(owner: string, mode: Mode): ProblemDraftBinding;
  remember_binding(owner: string, mode: Mode, binding: ProblemDraftBinding, announce: boolean): void;
  reset_binding(owner: string, mode: Mode): void;
  device_id(): string;
  capture(owner: string, value: ProblemDraftValue): ProblemDraftSubmissionSnapshot | undefined;
  pending(owner: string): boolean;
  sync(owner: string, request: ProblemDraftRequest): Promise<boolean>;
  complete(
    snapshot: ProblemDraftSubmissionSnapshot | undefined,
    submission: Submission,
    request: ProblemDraftRequest,
  ): Promise<boolean>;
};
type Runtime = {
  ProblemDraftLifecycle: new (
    session: () => Storage,
    local: () => Storage,
    announce: (owner: string, mode: Mode, binding: ProblemDraftBinding) => void,
  ) => Lifecycle;
};
let native: Lifecycle | undefined;

export function setProblemDraftLifecycleRuntime(module: Runtime) {
  native ??= new module.ProblemDraftLifecycle(
    () => sessionStorage,
    () => localStorage,
    (owner, mode, binding) => {
      if (typeof window !== 'undefined')
        window.dispatchEvent(new CustomEvent('theoremos-problem-draft-restored', { detail: { owner, mode, binding } }));
    },
  );
}

function lifecycle(): Lifecycle {
  if (!native) throw new Error('The problem draft runtime is unavailable');
  return native;
}

export function clearProblemDraftTabMemory() {
  native?.clear_memory();
}

export const problemDraftSignature = (value: ProblemDraftValue, title: string) => lifecycle().signature(value, title);
export const readProblemDraftBinding = (owner: string, mode: Mode) => lifecycle().read_binding(owner, mode);
export function rememberProblemDraftBinding(owner: string, mode: Mode, binding: ProblemDraftBinding, announce = false) {
  lifecycle().remember_binding(owner, mode, binding, announce);
}
export const resetProblemDraftBinding = (owner: string, mode: Mode) => lifecycle().reset_binding(owner, mode);
export const problemDraftDeviceId = () => lifecycle().device_id();
export const captureProblemDraftSubmission = (owner: string, value: ProblemDraftValue) =>
  lifecycle().capture(owner, value);
export const problemDraftSyncPending = (owner: string) => lifecycle().pending(owner);
export async function syncProblemDraftSubmissions(owner: string, request: ProblemDraftRequest) {
  return lifecycle().sync(owner, request);
}
export async function completeProblemDraftSubmission(
  snapshot: ProblemDraftSubmissionSnapshot | undefined,
  submission: Submission,
  request: ProblemDraftRequest,
) {
  return lifecycle().complete(snapshot, submission, request);
}
