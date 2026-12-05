import type { TaskDraft } from './draft';
import type { ResearchReleaseRef } from '../researchAssetTypes';

export const draftRecoveryStorageKey = 'theorem-os.web-draft-recovery.v1';
export const replacementReasons = ['template', 'reset', 'reuse', 'import', 'source', 'edit', 'paste'] as const;
export type ReplacementReason = (typeof replacementReasons)[number];
type Recovery = { draft: TaskDraft; libraries?: ResearchReleaseRef[]; reason: ReplacementReason; persisted: boolean };
type RecoveryStorage = Pick<Storage, 'getItem' | 'setItem' | 'removeItem'>;

type NativeRecovery = {
  readonly current?: Recovery;
  load(): void;
  remember(before: TaskDraft, after: TaskDraft, reason: ReplacementReason, libraries?: ResearchReleaseRef[]): void;
  clear(): void;
};
type RecoveryRuntime = { DraftRecovery: new (storage: () => RecoveryStorage) => NativeRecovery };
let runtime: RecoveryRuntime | undefined;

export function setDraftRecoveryRuntime(module: RecoveryRuntime) {
  runtime = module;
}

export class DraftRecovery {
  private instance?: NativeRecovery;

  constructor(private readonly storage: () => RecoveryStorage) {}

  private native() {
    if (!this.instance && runtime) this.instance = new runtime.DraftRecovery(this.storage);
    return this.instance;
  }

  get current() {
    return this.native()?.current;
  }

  load() {
    this.native()?.load();
  }

  remember(before: TaskDraft, after: TaskDraft, reason: ReplacementReason, libraries?: ResearchReleaseRef[]) {
    this.native()?.remember(before, after, reason, libraries);
  }

  clear() {
    this.native()?.clear();
  }
}
