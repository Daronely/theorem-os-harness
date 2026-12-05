import type { WebRun } from '../shared';

/**
 * Per-browser memory of the open run and of when the history was last seen. It holds no draft text or account
 * address; a run ID from another account simply matches nothing.
 */
export const resumeStorageKey = 'theorem-os.web-resume.v1';
/** 'full' once the reader opens the expert collaboration layer; anything else means the simple layer. */
export const collaborationDetailStorageKey = 'theorem-os.web-collaboration-detail.v1';
export type Resume = { selectedId: string; seenAt: string };
type ResumeStorage = Pick<Storage, 'getItem' | 'setItem'>;
// Reading window.localStorage itself throws where storage is blocked.
type StorageSource = () => ResumeStorage;
const terminal = (run: WebRun) => run.status !== 'queued' && run.status !== 'running';

export function readResume(storage: StorageSource): Resume | undefined {
  try {
    const value = JSON.parse(storage().getItem(resumeStorageKey) ?? 'null');
    return value &&
      typeof value.selectedId === 'string' &&
      /^[a-f0-9-]{0,36}$/u.test(value.selectedId) &&
      typeof value.seenAt === 'string' &&
      Number.isFinite(Date.parse(value.seenAt))
      ? { selectedId: value.selectedId, seenAt: value.seenAt }
      : undefined;
  } catch {
    return undefined;
  }
}

export function saveResume(storage: StorageSource, value: Resume) {
  try {
    storage().setItem(resumeStorageKey, JSON.stringify(value));
  } catch {
    /* Storage is optional; the workbench falls back to the newest run. */
  }
}

/** Runs that ended after the last visit, oldest first. */
export function finishedSince(runs: readonly WebRun[], seenAt: string): WebRun[] {
  const seen = Date.parse(seenAt);
  return runs
    .filter(run => terminal(run) && Date.parse(run.finishedAt ?? run.updatedAt) > seen)
    .sort((a, b) => (a.finishedAt ?? a.updatedAt).localeCompare(b.finishedAt ?? b.updatedAt));
}

/** A plan the owner can approve right now: drafted, not approved, and not being revised from their note. */
export const waitsForOwner = (run: WebRun) =>
  run.status === 'running' &&
  run.observation?.inspection.planApproval?.status === 'pending' &&
  !run.observation.inspection.planApproval.leadRevising;
