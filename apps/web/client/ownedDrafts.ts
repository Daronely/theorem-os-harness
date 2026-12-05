import { taskDraftStorageKey } from './draft';
import { draftRecoveryStorageKey } from './draftRecovery';
import { accountLogin, type WebSession } from '../shared';

export const draftOwnerStorageKey = 'theorem-os.web-draft-owner.v1';
export const submissionStorageKey = 'theorem-os.web-submission.v1';
export const researchSelectionStorageKey = 'theoremos.research.selection';
export const researchEnvironmentStorageKey = 'theoremos.research.selection.environment';
export const researchEntryStorageKey = 'theorem-os.research-entry.v1';
const keys = [
  taskDraftStorageKey,
  draftRecoveryStorageKey,
  submissionStorageKey,
  researchSelectionStorageKey,
  researchEnvironmentStorageKey,
  researchEntryStorageKey,
];
export const webDraftOwner = (session: WebSession) =>
  session.draftOwner ?? (session.account ? `account:${accountLogin(session.account)}` : session.csrfToken);
type StorageAccess = Pick<Storage, 'getItem' | 'setItem' | 'removeItem'>;

type NativeOwnedDrafts = {
  bind(owner: string): void;
  clear(): void;
  getItem(key: string): string | undefined;
  setItem(key: string, value: string): void;
  removeItem(key: string): void;
};
type OwnedDraftsRuntime = {
  OwnedDrafts: new (storage: () => StorageAccess, ownerKey: string, keys: string[]) => NativeOwnedDrafts;
};
let runtime: OwnedDraftsRuntime | undefined;

export function setOwnedDraftsRuntime(module: OwnedDraftsRuntime) {
  runtime = module;
}

/** Provides synchronous storage methods after the workbench browser module loads. */
export class OwnedDrafts {
  private instance?: NativeOwnedDrafts;
  constructor(private readonly storage: () => StorageAccess) {}
  private native() {
    if (!this.instance && runtime) this.instance = new runtime.OwnedDrafts(this.storage, draftOwnerStorageKey, keys);
    return this.instance;
  }
  bind(owner: string) {
    this.native()?.bind(owner);
  }
  clear() {
    this.native()?.clear();
  }
  getItem(key: string) {
    return this.native()?.getItem(key) ?? null;
  }
  setItem(key: string, value: string) {
    const native = this.native();
    if (!native) throw new Error('Draft owner unavailable');
    native.setItem(key, value);
  }
  removeItem(key: string) {
    this.native()?.removeItem(key);
  }
}
