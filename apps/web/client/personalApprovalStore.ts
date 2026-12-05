import type { WebCommandResult, WebObservation } from '../collaboration';

export type PersonalApprovalAttempt = { id: string; planVersion: string };
type ApprovalStorage = Pick<Storage, 'getItem' | 'setItem' | 'removeItem'>;
type ApprovalRequest = (url: string, init?: RequestInit) => Promise<{ receipt: WebCommandResult }>;
type CheckOptions = {
  root: string;
  attempt: PersonalApprovalAttempt;
  request: ApprovalRequest;
  missing(error: unknown): boolean;
  retry: boolean;
  currentPlanVersion?: string;
};
type ApprovalRuntime = {
  PersonalApproval: {
    read(storage: ApprovalStorage, owner: string, runId: string): PersonalApprovalAttempt | undefined;
    save(storage: ApprovalStorage, owner: string, runId: string, attempt: PersonalApprovalAttempt): void;
    needs_review(storage: ApprovalStorage, owner: string, runId: string): boolean;
    complete_review(storage: ApprovalStorage, owner: string, runId: string): void;
    record(
      storage: ApprovalStorage,
      owner: string,
      runId: string,
      attempt: PersonalApprovalAttempt,
      receipt: WebCommandResult,
    ): boolean;
    observed(attempt: PersonalApprovalAttempt, observation?: WebObservation): WebCommandResult | undefined;
    send(root: string, attempt: PersonalApprovalAttempt, request: ApprovalRequest): Promise<WebCommandResult>;
    check(
      root: string,
      attempt: PersonalApprovalAttempt,
      request: ApprovalRequest,
      missing: CheckOptions['missing'],
      retry: boolean,
      currentPlanVersion?: string,
    ): Promise<WebCommandResult | undefined>;
  };
};
let runtime: ApprovalRuntime | undefined;

export function setPersonalApprovalRuntime(module: ApprovalRuntime) {
  runtime = module;
}

function approval() {
  if (!runtime) throw new Error('The personal approval runtime is unavailable');
  return runtime.PersonalApproval;
}

export const readPersonalApproval: ReturnType<typeof approval>['read'] = (...args) => approval().read(...args);
export const savePersonalApproval: ReturnType<typeof approval>['save'] = (...args) => approval().save(...args);
export const personalApprovalNeedsReview: ReturnType<typeof approval>['needs_review'] = (...args) =>
  approval().needs_review(...args);
export const completePersonalApprovalReview: ReturnType<typeof approval>['complete_review'] = (...args) =>
  approval().complete_review(...args);
export const recordPersonalApproval: ReturnType<typeof approval>['record'] = (...args) => approval().record(...args);
export const observedPersonalApproval: ReturnType<typeof approval>['observed'] = (...args) =>
  approval().observed(...args);
export const sendPersonalApproval: ReturnType<typeof approval>['send'] = (...args) => approval().send(...args);
export function checkPersonalApproval({ root, attempt, request, missing, retry, currentPlanVersion }: CheckOptions) {
  return approval().check(root, attempt, request, missing, retry, currentPlanVersion);
}
