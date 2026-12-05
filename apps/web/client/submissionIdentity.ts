import type { WebRun, WebRunRequest, WebSavedKey } from '../shared';
import type { TaskDraft } from './draft';
import { submissionStorageKey } from './ownedDrafts';

type SubmissionStorage = Pick<Storage, 'getItem' | 'setItem' | 'removeItem'>;
export type NativeSubmissionIdentity = {
  readonly unresolved: boolean;
  prepare(visible: object): Promise<string>;
  clear(requestId?: string): void;
};
type LeanOptions = Pick<WebRunRequest, 'apiKey' | 'maxTotalTokens' | 'researchSelection' | 'saveKey'>;
type LeanResult = { run: WebRun; savedKeys?: WebSavedKey[]; keySaveFailed?: boolean };
type LeanSubmit = (
  draft: TaskDraft,
  options: LeanOptions,
  beforeSend: (id: string) => boolean,
  request: (url: string, init: RequestInit) => Promise<LeanResult>,
) => Promise<LeanResult | undefined>;
type Runtime = {
  SubmissionIdentity: new (storage: SubmissionStorage, key: string) => NativeSubmissionIdentity;
  submit_lean_run(identity: NativeSubmissionIdentity, ...args: Parameters<LeanSubmit>): ReturnType<LeanSubmit>;
};
let runtime: Runtime | undefined;

export function setSubmissionIdentityRuntime(module: Runtime) {
  runtime = module;
}

/** An uncertain POST keeps its identity through retries and refreshes. */
export class SubmissionIdentity {
  private native?: NativeSubmissionIdentity;

  constructor(
    private readonly storage: SubmissionStorage,
    private readonly storageKey = submissionStorageKey,
  ) {}

  private implementation() {
    if (!this.native && runtime) this.native = new runtime.SubmissionIdentity(this.storage, this.storageKey);
    return this.native;
  }

  get unresolved() {
    return this.implementation()?.unresolved ?? false;
  }

  requireNative() {
    const native = this.implementation();
    if (!native) throw new Error('The submission identity runtime is unavailable');
    return native;
  }

  async prepare<T extends { apiKey: string; saveKey?: boolean; requestId?: string }>(input: T): Promise<string> {
    const { apiKey: _key, saveKey: _save, requestId: _id, ...visible } = input;
    return this.requireNative().prepare(visible);
  }

  async submitLean(...args: Parameters<LeanSubmit>): ReturnType<LeanSubmit> {
    const native = this.implementation();
    if (!runtime || !native) throw new Error('The submission identity runtime is unavailable');
    return runtime.submit_lean_run(native, ...args);
  }

  clear(requestId?: string) {
    this.implementation()?.clear(requestId);
  }
}
