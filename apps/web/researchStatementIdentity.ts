import type { WebRun } from './shared';

/** Exact source bytes, environment and frozen formalization identity distinguish unbound statements. */
export function researchStatementIdentity(run: WebRun): string {
  return JSON.stringify([
    run.environment,
    run.source,
    run.formalization ? [run.formalization.id, run.formalization.evidenceSha256] : (run.formalizationId ?? null),
  ]);
}
