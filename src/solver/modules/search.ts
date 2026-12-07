import type { SolverRunState } from '../archive';
import type { MathAgentFailureDiagnostic } from '../../runtime/failureDiagnostic';
import type { ModelRequestStopReason } from '../../runtime/modelRequest';
import type { ResearchOperation } from './value';
import type { ProofRoute } from '../proofRoutes';
import { createProofRoutePriority } from '../routePriority';
import { openRoutes, type TaskRecord } from '../tasks';

export type ResearchBudget = Readonly<{ maxTurns: number; remainingMs: number; aborted: boolean }>;
export type ActionPlan = Readonly<{
  operation: ResearchOperation | 'stop';
  reason: 'continue' | 'budget-exhausted' | 'no-operation';
}>;

/** Resolve the recorded branch used to describe historical gap dependencies. */
function recordedTaskRoute(node: TaskRecord, tasks: readonly TaskRecord[]): ProofRoute | undefined {
  if (!node.alternativeRoutes?.length) return;
  const assigned = node.alternativeRoutes?.find(route => route.id === node.assignment?.routeId);
  if (assigned && node.status !== 'pending') return assigned;
  const routes = openRoutes(node);
  const compare = createProofRoutePriority(tasks).compareRoutes;
  const ranked = routes.toSorted(
    (a, b) => compare(a, b) || Number(b.id === node.assignment?.routeId) - Number(a.id === node.assignment?.routeId),
  );
  return ranked[0];
}
export function plannedTaskDependencyIds(node: TaskRecord, tasks: readonly TaskRecord[]): readonly string[] {
  const route = recordedTaskRoute(node, tasks);
  return route
    ? [...new Set([...node.task.dependsOn, ...route.prerequisiteTaskIds, route.closingTaskId])]
    : node.task.dependsOn;
}

/** M3 chooses actions; a selected action never changes mathematical acceptance. */
export function selectResearchAction(
  state: Readonly<SolverRunState>,
  options: readonly ResearchOperation[],
  budget: ResearchBudget,
): ActionPlan {
  if (budget.aborted || budget.remainingMs <= 0 || state.turns >= budget.maxTurns)
    return { operation: 'stop', reason: 'budget-exhausted' };
  return options.includes('direct')
    ? { operation: 'direct', reason: 'continue' }
    : { operation: 'stop', reason: 'no-operation' };
}

function structuredResearchFailure(diagnostic?: MathAgentFailureDiagnostic): string | undefined {
  if (!diagnostic) return undefined;
  const status = diagnostic.httpStatusCode;
  if (diagnostic.code === 'unauthorized' || status === 401 || status === 403) return 'math_model_authentication_failed';
  if (diagnostic.code === 'contextWindowExceeded') return 'math_model_context_window_exceeded';
  if (['usageLimitExceeded', 'rateLimitExceeded'].includes(diagnostic.code) || status === 429)
    return 'math_model_concurrency_limit';
  if (status === 408) return 'math_model_request_timeout';
  if (status !== undefined && status >= 400 && status < 500) return 'math_model_turn_failed';
  if (
    [
      'httpConnectionFailed',
      'responseStreamConnectionFailed',
      'responseStreamDisconnected',
      'responseTooManyFailedAttempts',
      'flexUnavailable',
      'serverOverloaded',
      'internalServerError',
    ].includes(diagnostic.code)
  )
    return diagnostic.reason === 'invalid_tool_call_arguments' ? 'math_model_tool_failed' : 'math_model_request_failed';
  if (diagnostic.code === 'other' && diagnostic.reason === 'invalid_tool_call_arguments')
    return 'math_model_tool_failed';
  if (diagnostic.code === 'other' && diagnostic.reason === 'upstream_request_failed')
    return 'math_model_request_failed';
  return diagnostic.code === 'other' ? undefined : 'math_model_turn_failed';
}

export function researchFailureReason(error?: string, diagnostic?: MathAgentFailureDiagnostic): string {
  // Host integrity failures retain priority over provider classifications.
  if (/^math_(?!(?:model_|codex_))/u.test(error ?? '')) return error!;
  const structured = structuredResearchFailure(diagnostic);
  if (structured) return structured;
  if (
    /^math_(?:model_(?:authentication_failed|concurrency_limit|request_failed|request_timeout|request_stopped|usage_unavailable|tool_failed|turn_failed|context_window_exceeded|context_capacity_blocked)|codex_transport_closed)$/u.test(
      error ?? '',
    )
  )
    return error!;
  if (/^math_model_api_key_(?:missing|environment_invalid)(?::|$)/u.test(error ?? ''))
    return 'math_model_authentication_failed';
  if (
    /\b(?:invalid|failed|missing|expired)\s+authentication\b|\bauthentication\s+(?:failed|failure|error|required)\b|\bunauthenticated\b|\bunauthorized\b|\b(?:invalid|incorrect|missing|expired|revoked)\s+(?:api[ _-]?key|access[ _-]?token|refresh[ _-]?token)\b|\bHTTP(?:\s+status)?\s*[:=]?\s*(?:401|403)\b|\bstatus(?:\s+code)?\s*[:=]?\s*(?:401|403)\b|\b(?:401\s+unauthorized|403\s+forbidden)\b/iu.test(
      error ?? '',
    )
  )
    return 'math_model_authentication_failed';
  if (/Concurrency limit exceeded|rate.?limit|\b429\b/iu.test(error ?? '')) return 'math_model_concurrency_limit';
  if (
    /contextWindowExceeded|context (?:window|length).{0,40}(?:exceed|limit)|maximum context length/iu.test(error ?? '')
  )
    return 'math_model_context_window_exceeded';
  if (/^math_codex_transport_closed(?::|$)/u.test(error ?? '')) return 'math_codex_transport_closed';
  if (/math_codex_rpc_timeout|timed?\s*out|timeout/iu.test(error ?? '')) return 'math_model_request_timeout';
  if (
    /stream disconnected|error sending request|connection (?:reset|closed)|ECONNRESET|ECONNREFUSED|EAI_AGAIN|fetch failed|service unavailable|temporarily unavailable|\b(?:500|502|503|504)\b/iu.test(
      error ?? '',
    )
  )
    return 'math_model_request_failed';
  if (
    /(?:error parsing|failed to (?:parse|deserialize)) (?:function|tool) (?:call|arguments)|(?:function|tool) (?:call|execution|response)\b[^\n]{0,120}\b(?:interrupted|cancelled|canceled|invalid JSON)\b/iu.test(
      error ?? '',
    )
  )
    return 'math_model_tool_failed';
  return 'math_model_turn_failed';
}

/** Host integrity errors precede trusted local stops, which precede provider classifications. */
export function researchFailureDetail(
  error: unknown,
  sessionError?: string,
  diagnostic?: MathAgentFailureDiagnostic,
  localStop?: ModelRequestStopReason,
): string | undefined {
  const messages: string[] = [];
  const seen = new Set<unknown>();
  for (let current = error; current !== undefined && !seen.has(current) && seen.size < 4;) {
    seen.add(current);
    if (typeof current === 'string') {
      messages.push(current);
      break;
    }
    if (!(current instanceof Error)) break;
    messages.push(current.message);
    current = current.cause;
  }
  if (sessionError) messages.push(sessionError);
  const first = messages[0];
  const hostError = messages.find(message => /^math_(?!(?:model_|codex_))/u.test(message));
  if (hostError) return hostError;
  if (localStop) return localStop;
  const structured = structuredResearchFailure(diagnostic);
  if (structured) return structured;
  const authentication = messages.find(
    message => researchFailureReason(message) === 'math_model_authentication_failed',
  );
  if (authentication) return authentication;
  return messages.find(message => researchFailureReason(message) !== 'math_model_turn_failed') ?? first;
}

export const recoverableResearchFailure = (error?: string): boolean => {
  const reason = researchFailureReason(error);
  return [
    'math_model_concurrency_limit',
    'math_model_request_failed',
    'math_model_request_timeout',
    'math_model_tool_failed',
    'math_codex_transport_closed',
    'math_model_context_window_exceeded',
  ].includes(reason);
};

/** Advisory reporting only; categories never change Lean acceptance. */
export function researchFailureCategory(
  error?: string,
):
  | 'network'
  | 'environment'
  | 'source'
  | 'proof'
  | 'protocol'
  | 'authentication'
  | 'rate_limit'
  | 'budget'
  | 'unknown'
  | undefined {
  if (!error) return undefined;
  if (
    /math_(?:lean_toolchain|lake_packages|verifier_unavailable|runtime_|path_|trusted_source)|proof environment|dependency cache|sandbox|FUSE|mksquashfs|squashfuse/iu.test(
      error,
    )
  )
    return 'environment';
  if (error === 'math_codex_provider_unreachable') return 'network';
  if (/math_(?:original_|task_source|construction_|local_module_)/u.test(error)) return 'source';
  if (
    /^math_codex_rpc_failed(?::|$)|^math_(?:(?:research_|review_)?delivery_invalid(?:_json)?|response_invalid|math-result_missing_or_too_large|math-result_requires_one_block)$/u.test(
      error,
    )
  )
    return 'protocol';
  const reason = researchFailureReason(error);
  if (['math_total_token_limit', 'math_model_usage_unavailable', 'math_initial_planning_limit'].includes(reason))
    return 'budget';
  if (reason === 'math_model_authentication_failed') return 'authentication';
  if (reason === 'math_model_concurrency_limit') return 'rate_limit';
  if (reason === 'math_model_tool_failed') return 'environment';
  if (['math_model_request_failed', 'math_model_request_timeout', 'math_codex_transport_closed'].includes(reason))
    return 'network';
  if (/unsolved goals|type mismatch|tactic.*failed|math_(?:proof_|task_proof_|lemma_)/iu.test(error)) return 'proof';
  return 'unknown';
}

export function planResearchRetry(
  error: string | undefined,
  attempts: number,
  state: Readonly<SolverRunState>,
  budget: ResearchBudget,
): Readonly<{ attempt: number; delayMs: number; reason: string }> | undefined {
  const reason = researchFailureReason(error);
  if (
    !recoverableResearchFailure(error) ||
    attempts >= 3 ||
    state.turns >= budget.maxTurns ||
    budget.aborted ||
    budget.remainingMs <= 0
  )
    return undefined;
  return { attempt: attempts + 1, delayMs: 10_000 * 2 ** attempts, reason };
}

/** Sustained provider outages cool down unlimited runs without retiring their workers. */
export function planResearchCooldown(
  error: string | undefined,
  cycles: number,
  budget: ResearchBudget,
): Readonly<{ cycle: number; delayMs: number; reason: string }> | undefined {
  const reason = researchFailureReason(error);
  if (
    budget.maxTurns !== Infinity ||
    budget.remainingMs !== Infinity ||
    budget.aborted ||
    ![
      'math_model_concurrency_limit',
      'math_model_request_failed',
      'math_model_request_timeout',
      'math_codex_transport_closed',
    ].includes(reason)
  )
    return undefined;
  // An oversized frame recurs while the same history is replayed; after one cooldown it is not transient.
  if (error === 'math_codex_transport_closed:frame_too_large' && cycles > 0) return undefined;
  return { cycle: cycles + 1, delayMs: Math.min(300_000, 60_000 * 2 ** Math.min(cycles, 3)), reason };
}

/** Resume only the unelapsed part of the saved interval when another dispatch is permitted. */
export function researchCooldownWait(
  nextRetryAt: number,
  now: number,
  allowed: boolean,
  turns: number,
  maxTurns: number,
  remainingMs: number,
): number | undefined {
  return !allowed || remainingMs <= 0 || turns >= maxTurns ? undefined : Math.max(0, nextRetryAt - now);
}
