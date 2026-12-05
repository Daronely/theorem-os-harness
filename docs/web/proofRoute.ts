import type { pageRuntime } from './pageRuntime';
import type { Locale } from './site';
import type { ProofWalkthrough } from './proofWalkthroughTypes';

/** The diagram uses the accepted proof's dependencies, independently of reading order. */
export function renderProofRoute(walkthrough: ProofWalkthrough, locale: Locale, expanded = true): string {
  const runtime = (globalThis as typeof globalThis & { theoremosPage: typeof pageRuntime }).theoremosPage;
  return runtime.render_proof_route(JSON.stringify(walkthrough), locale === 'en', expanded);
}
