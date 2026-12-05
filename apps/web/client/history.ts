import type { WebRun } from '../shared';
import { isAcceptedRun, isFaultedRun } from '../presentation';

export function historyCategory(run: WebRun) {
  if (run.status === 'queued' || run.status === 'running') return 'active';
  if (isAcceptedRun(run)) return 'passed';
  if (isFaultedRun(run)) return 'error';
  if (run.status === 'cancelled') return 'cancelled';
  return 'unproved';
}

/** The runs started from a version of run `id` (从这一版继续), oldest first: what came of the problem afterwards. */
export function continuationsOf(runs: readonly WebRun[], id: string): WebRun[] {
  return runs
    .filter(run => run.continueFrom?.runId === id && run.id !== id)
    .sort((a, b) => a.createdAt.localeCompare(b.createdAt));
}
