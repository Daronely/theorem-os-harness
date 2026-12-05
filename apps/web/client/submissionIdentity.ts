import { submissionStorageKey } from './ownedDrafts';

type SubmissionStorage = Pick<Storage, 'getItem' | 'setItem' | 'removeItem'>;
type NativeIdentity = {
  readonly unresolved: boolean;
  prepare(visible: object): Promise<string>;
  clear(requestId?: string): void;
};
type Runtime = { SubmissionIdentity: new (storage: SubmissionStorage, key: string) => NativeIdentity };
let runtime: Runtime | undefined;

export function setSubmissionIdentityRuntime(module: Runtime) {
  runtime = module;
}

/** An uncertain POST keeps its identity through retries and refreshes. */
export class SubmissionIdentity {
  private native?: NativeIdentity;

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

  async prepare<T extends { apiKey: string; saveKey?: boolean; requestId?: string }>(input: T): Promise<string> {
    const native = this.implementation();
    if (!native) throw new Error('The submission identity runtime is unavailable');
    const { apiKey: _key, saveKey: _save, requestId: _id, ...visible } = input;
    return native.prepare(visible);
  }

  clear(requestId?: string) {
    this.implementation()?.clear(requestId);
  }
}
