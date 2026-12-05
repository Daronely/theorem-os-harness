import type { ResearchDraftScope as SharedResearchDraftScope } from '../researchPersonalTypes';
export type ResearchDraftScope = SharedResearchDraftScope & { localRevision?: string };
export type ResearchDraft<T = unknown> = {
  schema: 'theorem-os.human-draft.v1';
  scope: ResearchDraftScope;
  value: T;
  summary: string;
  updatedAt: string;
  accountRevision?: number;
};
type DraftStorage = Pick<Storage, 'length' | 'key' | 'getItem' | 'setItem' | 'removeItem'>;
type NativeResearchDraftStore = {
  list<T>(owner: string, projectId: string, kind: ResearchDraftScope['kind']): ResearchDraft<T>[];
  save<T>(scope: ResearchDraftScope, value: T, summary: string, accountRevision?: number): ResearchDraft<T>;
  restore<T>(item: ResearchDraft<T>): ResearchDraft<T>;
  mark_account_revision<T>(draft: ResearchDraft<T>, revision: number): ResearchDraft<T> | undefined;
  remove(scope: ResearchDraftScope): void;
  remove_if_unchanged<T>(draft: ResearchDraft<T>): void;
};
type Runtime = {
  ResearchDraftStore: new (storage: DraftStorage) => NativeResearchDraftStore;
  research_draft_key(scope: ResearchDraftScope): string;
};
let runtime: Runtime | undefined;

export function setResearchDraftStoreRuntime(module: Runtime) {
  runtime = module;
}

function implementation() {
  if (!runtime) throw new Error('The local research draft runtime is unavailable');
  return runtime;
}

export const researchDraftKey = (scope: ResearchDraftScope) => implementation().research_draft_key(scope);

/** Draft identity includes the owner and the exact frozen source. */
export class ResearchDraftStore {
  private readonly native: NativeResearchDraftStore;
  constructor(storage: DraftStorage) {
    const NativeStore = implementation().ResearchDraftStore;
    this.native = new NativeStore(storage);
  }
  list<T>(owner: string, projectId: string, kind: ResearchDraftScope['kind']) {
    return this.native.list<T>(owner, projectId, kind);
  }
  save<T>(scope: ResearchDraftScope, value: T, summary: string, accountRevision?: number) {
    return this.native.save(scope, value, summary, accountRevision);
  }
  restore<T>(item: ResearchDraft<T>) {
    return this.native.restore(item);
  }
  markAccountRevision<T>(draft: ResearchDraft<T>, revision: number) {
    return this.native.mark_account_revision(draft, revision);
  }
  remove(scope: ResearchDraftScope) {
    this.native.remove(scope);
  }
  removeIfUnchanged<T>(draft: ResearchDraft<T>) {
    this.native.remove_if_unchanged(draft);
  }
}
