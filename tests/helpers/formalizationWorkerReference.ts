// The retired worker's input contract, kept as a reference for protocol parity tests.
import { z } from 'zod';
import {
  assertFormalizationEvidence,
  directFormalizationEvidenceSchema,
  type prepareFormalization,
} from '../../src/math/formalization';
import { defaultFormalizationWorkflow } from '../../src/math/formalizationWorkflow';
import { LEAN_STATEMENT_CONTEXT_PROTOCOL } from '../../src/math/leanStatementSemantic';
import type { MathAgentOptions } from '../../src/runtime/codexSession';
import { SUB2API_PROVIDER } from '../../src/runtime/sub2api';
import type { WorkerFormalizationAuditInput } from '../../apps/web/formalizationAuditTypes';
import {
  webFormalizationLimits,
  webFormalizationReason,
  type WorkerFormalizationInput,
} from '../../apps/web/formalizationTypes';

const formalizationWorkerInputObject = z
  .object({
    id: z.string().uuid(),
    original: z
      .string()
      .min(1)
      .max(webFormalizationLimits.maxOriginalBytes)
      .refine(value => value.trim().length > 0 && Buffer.byteLength(value) <= webFormalizationLimits.maxOriginalBytes),
    environment: z.enum(['standard', 'mathlib']),
    model: z.string().regex(/^[A-Za-z0-9][A-Za-z0-9._:/-]{0,127}$/u),
    effort: z.enum(['low', 'high', 'max']),
    apiKey: z.string().regex(/^[\x21-\x7e]{8,4096}$/u),
    provider: z
      .object({
        id: z.string().regex(/^[a-z][a-z0-9-]{0,39}$/u),
        name: z.string().max(200),
        baseUrl: z.string().url().max(512),
        harness: z.literal('codex').optional(),
        execution: z
          .object({ executable: z.string().min(1).max(4096).optional() })
          .strict()
          .optional(),
      })
      .strict(),
    maxRunSeconds: z.number().int().nonnegative().max(webFormalizationLimits.maxRunSeconds).default(0),
    maxTotalTokens: z
      .union([z.literal(0), z.number().int().min(10_000).max(webFormalizationLimits.maxTotalTokens)])
      .default(0),
    maxRounds: z.number().int().nonnegative().max(webFormalizationLimits.maxRounds).default(0),
    maxPlanningRounds: z.number().int().nonnegative().max(webFormalizationLimits.maxPlanningRounds).default(0),
    reviewers: z.literal(webFormalizationLimits.reviewers),
    contextProtocol: z.literal(LEAN_STATEMENT_CONTEXT_PROTOCOL).optional(),
    reviewMode: z.literal('direct').optional(),
    outputDelivery: z.enum(['native-schema', 'file']).optional(),
  })
  .strict();
const providerConfiguration = (
  input: { provider: { id: string; baseUrl: string }; model: string },
  context: z.RefinementCtx,
) => {
  let url: URL;
  try {
    url = new URL(input.provider.baseUrl);
  } catch {
    context.addIssue({ code: z.ZodIssueCode.custom, message: 'Unsupported provider configuration' });
    return;
  }
  const gateway = input.provider.id === SUB2API_PROVIDER.id;
  if (
    url.username ||
    url.password ||
    url.search ||
    url.hash ||
    (gateway
      ? url.protocol !== 'http:' ||
        url.pathname.replace(/\/$/u, '') !== '/v1' ||
        input.model !== SUB2API_PROVIDER.defaultModel
      : url.protocol !== 'https:')
  )
    context.addIssue({ code: z.ZodIssueCode.custom, message: 'Unsupported provider configuration' });
};
export const formalizationWorkerInputSchema = formalizationWorkerInputObject.superRefine(providerConfiguration);
export const formalizationAuditWorkerInputSchema = formalizationWorkerInputObject
  .pick({
    id: true,
    original: true,
    environment: true,
    model: true,
    effort: true,
    apiKey: true,
    provider: true,
    maxRunSeconds: true,
  })
  .extend({
    operation: z.literal('audit'),
    evidence: directFormalizationEvidenceSchema,
    maxTotalTokens: z.number().int().safe().nonnegative().max(webFormalizationLimits.maxTotalTokens),
  })
  .strict()
  .superRefine(providerConfiguration);

export function assertWebFormalizationAuditInput(input: WorkerFormalizationAuditInput) {
  assertFormalizationEvidence(input.evidence);
  const request = input.evidence.request;
  if (
    request.problemId !== input.id ||
    request.statement !== input.original ||
    request.environment !== input.environment ||
    request.model !== input.model ||
    request.effort !== input.effort ||
    request.execution !== 'model'
  )
    throw new Error('formalization_audit_binding_mismatch');
}

/** Add the host-only credential after the solver-visible mathematics environment has been projected. */
export function webFormalizationSessionOptions(
  options: MathAgentOptions,
  providerId: string,
  apiKey: string,
): MathAgentOptions {
  return {
    ...options,
    environment: {
      ...options.environment,
      [providerId === SUB2API_PROVIDER.id ? SUB2API_PROVIDER.apiKeyEnvironment : 'THEOREMOS_PROVIDER_API_KEY']: apiKey,
    },
  };
}

/** New direct requests generate and compile; older inputs retain their independent review workflow. */
export function webFormalizationPreparation(
  input: WorkerFormalizationInput,
  profile: string,
  buildManifestRef: string,
  executable = 'codex',
): Parameters<typeof prepareFormalization>[1] {
  const author = { model: input.model, effort: input.effort, profile, executable };
  const workflow = input.reviewMode === 'direct' ? undefined : defaultFormalizationWorkflow(author);
  if (workflow) {
    workflow.maxPlanningRounds = input.maxPlanningRounds;
    workflow.reviewScheduling = 'parallel';
  }
  return {
    problemId: input.id,
    statement: input.original,
    environment: input.environment,
    execution: 'model',
    ...author,
    ...(input.reviewMode === 'direct'
      ? { reviewMode: 'direct' as const }
      : { workflow, fidelityPolicy: 'task-preserving-v2' as const }),
    buildManifestRef,
    contextProtocol: input.contextProtocol ?? LEAN_STATEMENT_CONTEXT_PROTOCOL,
    outputDelivery: input.outputDelivery ?? 'file',
    maxRounds: input.maxRounds,
    maxRunSeconds: input.maxRunSeconds,
    maxTurnSeconds: 0,
    maxCompileSeconds: 0,
    maxTotalTokens: input.maxTotalTokens,
  };
}

/** Only a code crosses the worker boundary, never compiler/provider/model diagnostic text. */
export function formalizationStopReason(
  status: string,
  error: string | undefined,
  timedOut: boolean,
): { status: 'exhausted' | 'error'; reason: string } {
  const value = error ?? '';
  if (value.startsWith('math_total_token_limit') || value.startsWith('formalization_token_limit'))
    return { status: 'exhausted', reason: 'formalization_token_limit' };
  if (value.startsWith('formalization_time_limit') || timedOut)
    return { status: 'exhausted', reason: 'formalization_time_limit' };
  if (status === 'exhausted') return { status: 'exhausted', reason: 'formalization_rounds_exhausted' };
  const code = /^[a-z0-9_]+/u.exec(value)?.[0] ?? '';
  return { status: 'error', reason: webFormalizationReason.test(code) ? code : 'formalization_failed' };
}
