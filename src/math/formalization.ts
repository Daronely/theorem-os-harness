import fs from 'node:fs';
import path from 'node:path';
import { nativeProcess } from './nativeProcess';
import crypto from 'node:crypto';
import { z } from 'zod';
import { agentHarnessIdentitySchema } from './agentHarnessIdentity';
import {
  canonicalMathJson,
  mathDigest,
  readMathText,
  syncMathDirectory,
  writeMathFrozen,
  writeMathJsonDurable,
} from './mathRuntimeIo';
import { assertMathCanonicalPath } from './paths';
import {
  getLeanTaskEnvironment,
  recordedLeanTaskEnvironment,
  type LeanTaskEnvironmentConfig,
} from './leanTaskEnvironment';
import { bootstrapLeanTask, readLeanTaskReceipt } from './leanTask';
import { libraryPackDigest, parseLibraryPack, type LibraryPack } from './libraryPacks';
import { eraseFormalizationProofs, formalizationTargets } from './formalizationSource';
import { inspectScopedLeanDeclarations } from './leanSource';
import {
  leanStatementContextCommands,
  leanStatementStructuresSchema,
  parseLeanStatementContexts,
} from './leanStatementContext';
import {
  LEAN_STATEMENT_CONTEXT_PROTOCOL,
  allowsOmittedLibraryContext,
  hasStructureContext,
  leanStatementContextProtocolSchema,
  leanStatementSemanticSchema,
} from './leanStatementSemantic';
import {
  formalizationRetrievalConfigurationSchema,
  formalizationRetrievalSchema,
  prepareFormalizationRetrieval,
  assertFormalizationRetrieval,
  type FormalizationRetrievalSource,
} from './formalizationRetrieval';
import { LAKE_CONFIGURATION_FILES } from './mathConstructionSources';
import {
  formalizationPlanSchema,
  assertFormalizationPlan,
  assertFormalizationPlanReady,
  assertFormalizationPlanCandidate,
} from './formalizationPlan';
import {
  formalizationWorkflowSchema,
  assertFormalizationWorkflow,
  formalizationModelConfigurationDigest,
  distinctFormalizationModelConfigurations,
} from './formalizationWorkflow';
import { formalizationReferenceResultSchema, assertFormalizationReferenceResult } from './formalizationReference';
import {
  assertStructuredSemanticReview,
  resolveReviewEnvironment,
  persistedStructuredSemanticReviewSchema,
  type ReviewStatementSnapshot,
  type StructuredReviewInput,
} from './formalizationSemanticReview';
import { fidelityPolicySchema, fidelityReferenceInput } from './formalizationFidelity';
import {
  formalizationExemplarSchema,
  formalizationExemplarsSchema,
  formalizationExemplarInput,
  prepareFormalizationExemplars,
  type FormalizationExemplarSource,
} from './formalizationExemplars';
import {
  FORMALIZATION_NAMES_FILE,
  formalizationNameCompatibilitySchema,
  prepareFormalizationNameCompatibility,
  type FormalizationNameCompatibilitySource,
} from './formalizationNameCompatibility';
import { formalizationFalsificationSchema } from './formalizationRefutation';
import {
  assertFormalizationLibraryPack,
  formalizationLibrarySchema,
  prepareFormalizationLibrary,
} from './formalizationLibrary';

const hash = z.string().regex(/^[a-f0-9]{64}$/u);
const text = z
  .string()
  .min(1)
  .max(32_000)
  .refine(value => value.trim().length > 0);
const original = z
  .string()
  .min(1)
  .max(256 * 1024)
  .refine(
    value =>
      value.trim().length > 0 &&
      Buffer.byteLength(value, 'utf8') <= 256 * 1024 &&
      Buffer.from(value, 'utf8').toString('utf8') === value &&
      !/[\x00-\x08\x0b\x0c\x0e-\x1f\x7f]/u.test(value),
  );
const target = z.object({ name: text, declarationHash: hash }).strict();
// Zero removes the corresponding execution limit; positive values preserve legacy bounded requests.
const executionLimit = z.number().int().safe().nonnegative();
export const formalizationNotesSchema = z
  .object({
    coverage: z
      .array(z.object({ originalText: text, targetNames: z.array(text).min(1).max(256), explanation: text }).strict())
      .min(1)
      .max(256),
    assumptions: z.array(text).max(256),
    assumptionsExplanation: text,
    definitionsExplanation: text,
  })
  .strict();
export const formalizationCandidateSchema = formalizationNotesSchema
  .extend({
    source: z
      .string()
      .min(1)
      .max(128 * 1024),
  })
  .strict();
const generationInputSchema = z
  .object({
    problemId: text,
    statement: original,
    environment: z.enum(['standard', 'mathlib']),
    toolchain: text,
    round: z.number().int().positive(),
    feedback: z.string().max(16_000).optional(),
    previousCandidate: formalizationCandidateSchema.optional(),
    plan: formalizationPlanSchema.optional(),
    planDigest: hash.optional(),
    retrieval: formalizationRetrievalSchema.optional(),
    exemplars: z.array(formalizationExemplarSchema).min(1).max(32).optional(),
  })
  .strict();
export const formalizationPlanningInputSchema = z
  .object({
    problemId: text,
    statement: original,
    environment: z.enum(['standard', 'mathlib']),
    toolchain: text,
    round: z.number().int().positive(),
    planningRound: z.number().int().positive(),
    feedback: z.string().max(16_000).optional(),
    exemplars: z.array(formalizationExemplarSchema).min(1).max(32).optional(),
  })
  .strict();
export const formalizationRequestSchema = z
  .object({
    schema: z.enum([
      'theorem-os.formalization-request.v1',
      'theorem-os.formalization-request.v2',
      'theorem-os.formalization-request.v3',
    ]),
    problemId: z.string().regex(/^[A-Za-z0-9_-]{1,128}$/u),
    statement: original,
    statementSha256: hash,
    environment: z.enum(['standard', 'mathlib']),
    environmentDigest: hash,
    execution: z.enum(['model', 'replay']),
    model: text,
    effort: text,
    profile: text,
    executable: text,
    /** Missing on historical requests, whose file submission protocol must remain unchanged. */
    outputDelivery: z.enum(['native-schema', 'file']).optional(),
    agentHarness: agentHarnessIdentitySchema.optional(),
    buildManifestRef: text,
    buildDigest: hash,
    maxRounds: executionLimit,
    maxRunSeconds: executionLimit,
    maxTurnSeconds: executionLimit,
    maxCompileSeconds: executionLimit,
    maxTotalTokens: executionLimit,
    reviewMode: z.literal('direct').optional(),
    statementOnly: z.literal(true).optional(),
    workflow: formalizationWorkflowSchema.optional(),
    contextProtocol: leanStatementContextProtocolSchema.optional(),
    fidelityPolicy: fidelityPolicySchema.optional(),
    retrieval: formalizationRetrievalConfigurationSchema.optional(),
    exemplars: formalizationExemplarsSchema.optional(),
    compatibility: formalizationNameCompatibilitySchema.optional(),
    falsification: formalizationFalsificationSchema.optional(),
    library: formalizationLibrarySchema.optional(),
  })
  .strict();
export type FormalizationRequest = z.infer<typeof formalizationRequestSchema>;
export type FormalizationCandidate = z.infer<typeof formalizationCandidateSchema>;

export const formalizationTranslationSchema = z
  .object({
    snapshotDigest: hash,
    mathematics: text,
    assumptions: z.array(text).max(256),
    definitions: z.array(text).max(256),
    targets: z
      .array(z.object({ name: text, mathematics: text }).strict())
      .min(1)
      .max(256),
  })
  .strict();
export const formalizationReviewSchema = z
  .object({
    inputDigest: hash,
    snapshotDigest: hash,
    translationDigest: hash,
    verdict: z.enum(['approved', 'changes_requested', 'unknown']),
    summary: text,
    checks: z
      .object({ equivalent: z.boolean(), complete: z.boolean(), assumptions: z.boolean(), definitions: z.boolean() })
      .strict(),
    issues: z.array(text).max(256),
  })
  .strict();
export type FormalizationTranslation = z.infer<typeof formalizationTranslationSchema>;
export type FormalizationReview = z.infer<typeof formalizationReviewSchema>;
const evidenceReviewSchema = z.union([formalizationReviewSchema, persistedStructuredSemanticReviewSchema]);

const contextSchema = z
  .object({
    type: text,
    constants: z
      .array(
        z
          .object({ name: z.string(), module: z.string(), type: z.string(), definition: z.string().optional() })
          .strict(),
      )
      .max(256),
    omitted: z.array(z.string()).max(257),
    references: z
      .object({
        statement: z.array(z.object({ name: z.string(), file: z.string() }).strict()),
        proof: z.array(z.unknown()).length(0),
      })
      .strict()
      .optional(),
    bindings: z
      .object({
        binders: z
          .array(
            z
              .object({
                id: text,
                name: text,
                type: text,
                kind: z.enum(['explicit', 'implicit', 'strictImplicit', 'instanceImplicit']),
                dependencies: z.array(text).max(256),
              })
              .strict(),
          )
          .max(256),
        conclusion: text,
        conclusionDependencies: z.array(text).max(256),
      })
      .strict()
      .optional(),
    semantic: leanStatementSemanticSchema.optional(),
    structures: leanStatementStructuresSchema.optional(),
  })
  .strict();
export const formalizationSnapshotSchema = z
  .object({
    schema: z.literal('theorem-os.formalization-snapshot.v1'),
    source: z
      .string()
      .min(1)
      .max(128 * 1024),
    sourceSha256: hash,
    environment: z.enum(['standard', 'mathlib']),
    environmentDigest: hash,
    targets: z
      .array(target.extend({ context: contextSchema }).strict())
      .min(1)
      .max(256),
  })
  .strict();
const sessionSchema = z
  .object({
    role: z.enum(['plan', 'generate', 'backtranslate', 'compare']),
    threadId: text,
    turnId: text,
    status: z.enum(['completed', 'submitted']),
    completionReason: z.literal('validated-output').optional(),
    inputDigest: hash,
    outputDigest: hash,
    model: text,
    effort: text,
    usage: z.record(z.unknown()),
    reviewerId: z.string().optional(),
    configurationDigest: hash.optional(),
  })
  .strict()
  .superRefine((session, context) => {
    if (session.status === 'submitted' && session.completionReason !== 'validated-output')
      context.addIssue({
        code: 'custom',
        message: 'Submitted formalization sessions require validated-output completion.',
      });
  });
const workflowEvidenceSchema = z
  .object({
    schema: z.enum(['theorem-os.formalization-workflow-evidence.v2', 'theorem-os.formalization-workflow-evidence.v3']),
    plan: z.object({ input: formalizationPlanningInputSchema, output: formalizationPlanSchema, digest: hash }).strict(),
    reviews: z
      .array(
        z
          .object({
            reviewerId: text,
            review: evidenceReviewSchema,
            correspondence: formalizationReferenceResultSchema.optional(),
          })
          .strict(),
      )
      .min(1)
      .max(5),
    reviewAgreement: z.literal('unanimous'),
    distinctModelConfigurations: z.number().int().positive(),
    profileDigest: hash,
    selectionPolicy: z.literal('first-unanimously-approved'),
    reference: formalizationReferenceResultSchema.optional(),
  })
  .strict();
export const reviewedFormalizationEvidenceSchema = z
  .object({
    schema: z.enum([
      'theorem-os.formalization-evidence.v1',
      'theorem-os.formalization-evidence.v2',
      'theorem-os.formalization-evidence.v3',
    ]),
    status: z.literal('approved'),
    authority: z.literal('model'),
    method: z.literal('independent-backtranslation-and-comparison'),
    execution: z.enum(['model', 'replay']),
    modelInvoked: z.boolean(),
    proofVerified: z.literal(false),
    request: formalizationRequestSchema,
    requestDigest: hash,
    candidate: formalizationCandidateSchema,
    inputDigest: hash,
    generation: z.object({ input: generationInputSchema, output: formalizationCandidateSchema }).strict(),
    sourceSha256: hash,
    targets: z.array(target).min(1).max(256),
    snapshot: formalizationSnapshotSchema,
    snapshotDigest: hash,
    compilation: z
      .object({
        exitCode: z.literal(0),
        timedOut: z.literal(false),
        sourceSha256: hash,
        environmentDigest: hash,
        diagnostics: z.record(z.unknown()),
      })
      .strict(),
    translation: formalizationTranslationSchema,
    translationDigest: hash,
    review: evidenceReviewSchema,
    sessions: z.array(sessionSchema).min(3).max(8),
    approvedAt: z.string().datetime(),
    round: z.number().int().positive(),
    workflow: workflowEvidenceSchema.optional(),
  })
  .strict();
export type ReviewedFormalizationEvidence = z.infer<typeof reviewedFormalizationEvidenceSchema>;
export const directFormalizationEvidenceSchema = reviewedFormalizationEvidenceSchema
  .omit({
    translation: true,
    translationDigest: true,
    review: true,
    workflow: true,
  })
  .extend({
    schema: z.literal('theorem-os.formalization-evidence.v4'),
    authority: z.literal('compiler'),
    method: z.literal('generation-and-compilation'),
    semanticReview: z.literal('not-performed'),
    sessions: z.array(sessionSchema).length(1),
    translation: z.undefined().optional(),
    translationDigest: z.undefined().optional(),
    review: z.undefined().optional(),
    workflow: z.undefined().optional(),
  })
  .strict();
export type DirectFormalizationEvidence = z.infer<typeof directFormalizationEvidenceSchema>;
export const formalizationEvidenceSchema = z.union([
  reviewedFormalizationEvidenceSchema,
  directFormalizationEvidenceSchema,
]);
export type FormalizationEvidence = z.infer<typeof formalizationEvidenceSchema>;

/** A host-compiled statement, with no claim that its natural-language meaning has been approved. */
export const formalizationCompiledCandidateSchema = reviewedFormalizationEvidenceSchema
  .pick({
    request: true,
    requestDigest: true,
    candidate: true,
    inputDigest: true,
    sourceSha256: true,
    targets: true,
    snapshot: true,
    snapshotDigest: true,
    compilation: true,
    round: true,
  })
  .extend({ schema: z.literal('theorem-os.formalization-compiled-candidate.v1') })
  .strict();
export type FormalizationCompiledCandidate = z.infer<typeof formalizationCompiledCandidateSchema>;
export function formalizationCompiledCandidate(
  value: Omit<FormalizationCompiledCandidate, 'schema'>,
): FormalizationCompiledCandidate {
  const {
    request,
    requestDigest,
    candidate,
    inputDigest,
    sourceSha256,
    targets,
    snapshot,
    snapshotDigest,
    compilation,
    round,
  } = value;
  return formalizationCompiledCandidateSchema.parse({
    schema: 'theorem-os.formalization-compiled-candidate.v1',
    request,
    requestDigest,
    candidate,
    inputDigest,
    sourceSha256,
    targets,
    snapshot,
    snapshotDigest,
    compilation,
    round,
  });
}
/** Proof work is bound to the request and statement, independently of review rounds and receipt timestamps. */
export function formalizationCompiledCandidateDigest(value: FormalizationCompiledCandidate): string {
  const { requestDigest, inputDigest, sourceSha256, snapshotDigest, targets } = value;
  return formalizationDigest({ requestDigest, inputDigest, sourceSha256, snapshotDigest, targets });
}

export const formalizationDigest = (value: unknown): string => mathDigest(canonicalMathJson(value));
export const formalizationInputDigest = (request: FormalizationRequest, candidate: FormalizationCandidate): string =>
  formalizationDigest({ requestDigest: formalizationDigest(request), candidate });

/** The environment a saved request recorded. Only new requests and resumed runs require the current pins. */
function requestEnvironment(
  request: Pick<FormalizationRequest, 'environment' | 'environmentDigest'>,
): LeanTaskEnvironmentConfig {
  const environment = recordedLeanTaskEnvironment(request.environment, request.environmentDigest);
  if (!environment) throw new Error('formalization_request_environment_unknown');
  return environment;
}

/** Only the source, host observation and blind translation cross the shared semantic review seam. */
export function formalizationReviewInput(
  request: FormalizationRequest,
  candidate: FormalizationCandidate,
  snapshot: z.infer<typeof formalizationSnapshotSchema>,
  translation: FormalizationTranslation,
  reviewer: { reviewerId?: string; planDigest?: string } = {},
): StructuredReviewInput {
  const inputDigest = formalizationInputDigest(request, candidate),
    caseId = 'case_' + inputDigest;
  const environment = requestEnvironment(request);
  return {
    schema: 'theorem-os.formalization-review-input.v2',
    role: 'recheck',
    caseId,
    baseInputDigest: inputDigest,
    original: request.statement,
    header: '',
    candidate: candidate.source,
    observation: {
      schema: 'theorem-os.formalization-review-observation.v2',
      caseId,
      inputDigest,
      sourceSha256: snapshot.sourceSha256,
      environment: resolveReviewEnvironment(
        {
          sourceToolchain: environment.toolchain,
          ...(environment.mathlibRevision ? { sourceMathlibRevision: environment.mathlibRevision } : {}),
        },
        request.environment,
        environment,
      ),
      status: 'elaborated',
      snapshot: snapshot as ReviewStatementSnapshot,
      snapshotDigest: formalizationDigest(snapshot),
      diagnostics: '',
    },
    translation,
    ...reviewer,
    ...(request.fidelityPolicy ? { fidelityPolicy: request.fidelityPolicy } : {}),
  };
}

// Diagnostics are bounded independently of the candidate limits. Offsets use JavaScript
// UTF-16 code units, and excerpts always come from the unchanged input strings.
function coverageExcerpt(value: string, focus = 0, limit = 160) {
  let start = Math.max(0, focus - Math.floor(limit / 2)),
    end = Math.min(value.length, start + limit);
  if (start > 0 && /[\uDC00-\uDFFF]/u.test(value[start] ?? '')) start--;
  if (end < value.length && /[\uDC00-\uDFFF]/u.test(value[end] ?? '')) end--;
  return { text: value.slice(start, end), start, end, truncated: start > 0 || end < value.length };
}

function coverageSourceHints(statement: string, quote: string) {
  const characters = Array.from(quote),
    hints: {
      statementStart: number;
      statementEnd: number;
      quotedExcerpt: ReturnType<typeof coverageExcerpt>;
      sourceExcerpt: ReturnType<typeof coverageExcerpt>;
      difference: { quoteOffset: number; statementOffset: number; submitted: string; original: string };
    }[] = [];
  if (characters.length < 8) return hints;
  const width = Math.min(24, Math.floor(characters.length / 2)),
    starts = new Set<number>();
  const prefix = characters.slice(0, width).join(''),
    suffix = characters.slice(-width).join('');
  // A single character edit leaves one end anchor intact. Bound repeated-anchor
  // searches; this is a repair hint, never fuzzy admission or an exhaustive search.
  for (const [anchor, fromEnd] of [
    [prefix, false],
    [suffix, true],
  ] as const) {
    let cursor = 0;
    for (let count = 0; count < 16; count++) {
      const found = statement.indexOf(anchor, cursor);
      if (found < 0) break;
      if (fromEnd) for (let shift = -2; shift <= 2; shift++) starts.add(found - (quote.length - suffix.length) + shift);
      else starts.add(found);
      cursor = found + 1;
    }
  }
  for (const start of starts) {
    if (start < 0 || start >= statement.length || /[\uDC00-\uDFFF]/u.test(statement[start])) continue;
    let offset = 0;
    while (offset < quote.length && quote[offset] === statement[start + offset]) offset++;
    if (offset === quote.length) continue;
    if (offset > 0 && /[\uDC00-\uDFFF]/u.test(quote[offset])) offset--;
    const submitted = String.fromCodePoint(quote.codePointAt(offset)!);
    const originalPoint = statement.codePointAt(start + offset),
      original = originalPoint === undefined ? '' : String.fromCodePoint(originalPoint);
    for (const [removed, added] of [
      [submitted, original],
      [submitted, ''],
      ['', original],
    ]) {
      if ((!removed && !added) || removed === added) continue;
      const rest = quote.slice(offset + removed.length),
        end = start + offset + added.length + rest.length;
      if (
        !statement.startsWith(added + rest, start + offset) ||
        /[\uDC00-\uDFFF]/u.test(statement[end] ?? '') ||
        hints.some(item => item.statementStart === start && item.statementEnd === end)
      )
        continue;
      hints.push({
        statementStart: start,
        statementEnd: end,
        quotedExcerpt: coverageExcerpt(quote, offset),
        sourceExcerpt: coverageExcerpt(statement.slice(start, end), offset),
        difference: { quoteOffset: offset, statementOffset: start + offset, submitted: removed, original: added },
      });
      if (hints.length === 2) return hints;
    }
  }
  return hints;
}

function invalidCoverage(detail: Record<string, unknown>): never {
  throw new Error('formalization_coverage_invalid: ' + JSON.stringify(detail));
}

const coverageTargetSummary = (names: string[]) => ({
  names: names.slice(0, 8).map(name => coverageExcerpt(name, 0, 80)),
  total: names.length,
  truncated: names.length > 8,
});

export const FORMALIZED_QUESTION_PROBE = 'theorem formalizedQuestionCheck : _root_.formalizedQuestion := by sorry\n';

function statementOnlySource(source: string, targets = formalizationTargets(source)): string {
  const tail = '\n' + FORMALIZED_QUESTION_PROBE;
  const definition = inspectScopedLeanDeclarations(source).find(
    item => item.kind === 'definition' && item.qualifiedName === 'formalizedQuestion',
  );
  if (
    !source.endsWith(tail) ||
    targets.length !== 1 ||
    targets[0]?.name !== 'formalizedQuestionCheck' ||
    !definition ||
    !/^def[ \t]+formalizedQuestion\s*:\s*Prop\s*:=/u.test(source.slice(definition.startOffset))
  )
    throw new Error(
      'formalization_statement_only_shape: Define formalizedQuestion : Prop in the root namespace and end the file with ' +
        FORMALIZED_QUESTION_PROBE.trimEnd(),
    );
  // The compiler checks this exact prefix before it elaborates the trailing probe.
  return source.slice(0, -FORMALIZED_QUESTION_PROBE.length);
}

export function assertFormalizationCandidate(
  request: FormalizationRequest,
  candidate: FormalizationCandidate,
): { name: string; declarationHash: string }[] {
  const targets = formalizationTargets(candidate.source),
    names = new Set(targets.map(item => item.name)),
    covered = new Set<string>();
  if (request.statementOnly) statementOnlySource(candidate.source, targets);
  for (const [index, item] of candidate.coverage.entries()) {
    if (!request.statement.includes(item.originalText))
      invalidCoverage({
        field: `coverage[${index}].originalText`,
        reason: 'not_exact_source_substring',
        instruction:
          'Copy an exact substring from INPUT.statement. Possible source matches are location hints only; verify against the original.',
        quotedText: coverageExcerpt(item.originalText),
        offsetUnit: 'UTF-16 code units; end offsets are exclusive',
        possibleSourceMatches: coverageSourceHints(request.statement, item.originalText),
      });
    const unknown = item.targetNames.findIndex(name => !names.has(name));
    if (unknown >= 0)
      invalidCoverage({
        field: `coverage[${index}].targetNames[${unknown}]`,
        reason: 'unknown_target',
        instruction: 'Use the exact name of a theorem or lemma declared in candidate.source.',
        submitted: coverageExcerpt(item.targetNames[unknown]),
        validTargets: coverageTargetSummary([...names]),
      });
    item.targetNames.forEach(name => covered.add(name));
  }
  if (covered.size !== names.size)
    invalidCoverage({
      field: 'coverage',
      reason: 'uncovered_targets',
      instruction:
        'Include every declared theorem or lemma in at least one coverage entry using an exact original-text quote.',
      uncoveredTargets: coverageTargetSummary([...names].filter(name => !covered.has(name))),
    });
  return targets;
}

export function prepareFormalization(
  directory: string,
  input: Omit<
    FormalizationRequest,
    | 'schema'
    | 'statementSha256'
    | 'environmentDigest'
    | 'buildDigest'
    | 'retrieval'
    | 'exemplars'
    | 'compatibility'
    | 'library'
  > & {
    retrieval?: FormalizationRetrievalSource;
    exemplars?: FormalizationExemplarSource;
    compatibility?: FormalizationNameCompatibilitySource;
    libraryCatalog?: { file: string; digest: string };
  },
): FormalizationRequest {
  directory = path.resolve(directory);
  assertMathCanonicalPath(directory);
  if (fs.existsSync(directory)) throw new Error('formalization_directory_exists');
  const {
    retrieval: retrievalSource,
    exemplars: exemplarSource,
    compatibility: compatibilitySource,
    libraryCatalog,
    ...base
  } = input;
  const retrieval = retrievalSource ? prepareFormalizationRetrieval(retrievalSource, input.environment) : undefined;
  const exemplars = exemplarSource ? prepareFormalizationExemplars(exemplarSource, input.statement) : undefined;
  const compatibility = compatibilitySource ? prepareFormalizationNameCompatibility(compatibilitySource) : undefined;
  const request = formalizationRequestSchema.parse({
    ...base,
    schema: 'theorem-os.formalization-request.v3',
    outputDelivery: input.outputDelivery ?? (input.statementOnly ? 'file' : 'native-schema'),
    contextProtocol: input.contextProtocol ?? LEAN_STATEMENT_CONTEXT_PROTOCOL,
    ...(retrieval ? { retrieval: retrieval.configuration } : {}),
    ...(exemplars ? { exemplars } : {}),
    ...(compatibility ? { compatibility: compatibility.configuration } : {}),
    ...(libraryCatalog ? { library: prepareFormalizationLibrary(libraryCatalog, input.environment) } : {}),
    statementSha256: mathDigest(input.statement),
    environmentDigest: getLeanTaskEnvironment(input.environment).dependencyDigest,
    buildDigest: mathDigest(readMathText(input.buildManifestRef, 8_000_000)),
  });
  assertRequestWorkflow(request);
  fs.mkdirSync(directory, { recursive: true, mode: 0o700 });
  if (retrieval) writeMathFrozen(path.join(directory, 'retrieval-corpus.json'), retrieval.corpusText);
  if (compatibility) writeMathFrozen(path.join(directory, FORMALIZATION_NAMES_FILE), compatibility.namesText);
  writeMathJsonDurable(path.join(directory, 'request.json'), request, 0o400);
  return request;
}

export function readFormalizationRequest(directory: string): FormalizationRequest {
  assertMathCanonicalPath(path.resolve(directory, 'request.json'));
  const request = formalizationRequestSchema.parse(
    JSON.parse(readMathText(path.join(directory, 'request.json'), 2_000_000)),
  );
  assertRequestWorkflow(request);
  if (
    mathDigest(request.statement) !== request.statementSha256 ||
    getLeanTaskEnvironment(request.environment).dependencyDigest !== request.environmentDigest
  )
    throw new Error('formalization_request_identity_changed');
  return request;
}

function assertRequestWorkflow(request: FormalizationRequest): void {
  if (request.statementOnly && request.reviewMode !== 'direct')
    throw new Error('formalization_statement_only_requires_direct');
  if (
    request.library &&
    (request.schema !== 'theorem-os.formalization-request.v3' ||
      request.environment !== 'mathlib' ||
      request.library.environmentDigest !== request.environmentDigest ||
      new Set(request.library.modules.map(module => module.file)).size !== request.library.modules.length)
  )
    throw new Error('formalization_library_configuration_invalid');
  if (
    request.reviewMode === 'direct' &&
    (request.schema !== 'theorem-os.formalization-request.v3' ||
      request.workflow ||
      request.fidelityPolicy ||
      request.retrieval ||
      request.exemplars ||
      request.falsification)
  )
    throw new Error('formalization_direct_review_configuration_invalid');
  if (request.fidelityPolicy && (request.schema !== 'theorem-os.formalization-request.v3' || !request.workflow))
    throw new Error('formalization_fidelity_requires_planned_v3');
  if (
    request.retrieval &&
    (request.schema !== 'theorem-os.formalization-request.v3' || !request.workflow || request.environment !== 'mathlib')
  )
    throw new Error('formalization_retrieval_requires_planned_mathlib_v3');
  if (request.retrieval) {
    const environment = requestEnvironment(request);
    if (
      request.retrieval.environmentDigest !== request.environmentDigest ||
      request.retrieval.toolchain !== environment.toolchain ||
      request.retrieval.mathlibRevision !== environment.mathlibRevision
    )
      throw new Error('formalization_retrieval_environment_mismatch');
  }
  if (request.exemplars && (request.schema !== 'theorem-os.formalization-request.v3' || !request.workflow))
    throw new Error('formalization_exemplars_require_planned_v3');
  // The gate reads kernel types, which only the semantic context protocols export.
  if (
    request.compatibility &&
    (request.schema !== 'theorem-os.formalization-request.v3' || request.contextProtocol === undefined)
  )
    throw new Error('formalization_compatibility_requires_semantic_v3');
  // The refutation harness imports the candidate module and elaborates against its kernel types.
  if (
    request.falsification &&
    (request.schema !== 'theorem-os.formalization-request.v3' ||
      !request.workflow ||
      request.contextProtocol === undefined ||
      request.environment !== 'mathlib')
  )
    throw new Error('formalization_falsification_requires_semantic_mathlib_v3');
  if (request.schema !== 'theorem-os.formalization-request.v3' && request.contextProtocol !== undefined)
    throw new Error('formalization_request_context_protocol_version_mismatch');
  if (
    request.schema !== 'theorem-os.formalization-request.v3' &&
    (request.schema === 'theorem-os.formalization-request.v2') !== Boolean(request.workflow)
  )
    throw new Error('formalization_request_workflow_version_mismatch');
  if (request.workflow) assertFormalizationWorkflow(request.workflow);
}

/** These checks bind host observations; they do not turn a model's semantic judgment into a mathematical proof. */
export function assertFormalizationEvidence(evidence: FormalizationEvidence): void {
  const e = formalizationEvidenceSchema.parse(evidence),
    r = e.request;
  if (nativeProcess) {
    nativeProcess.validateFormalizationEvidence(e);
    return;
  }
  assertRequestWorkflow(r);
  if (Boolean(r.retrieval) !== Boolean(e.generation.input.retrieval))
    throw new Error('formalization_retrieval_input_mismatch');
  // Exemplars are frozen in the request, so both roles must have received exactly those pairs.
  const exemplarInput = r.exemplars ? canonicalMathJson(formalizationExemplarInput(r.exemplars)) : undefined;
  if (
    (e.generation.input.exemplars ? canonicalMathJson(e.generation.input.exemplars) : undefined) !== exemplarInput ||
    (e.workflow?.plan.input.exemplars ? canonicalMathJson(e.workflow.plan.input.exemplars) : undefined) !==
      exemplarInput
  )
    throw new Error('formalization_exemplar_input_mismatch');
  if (r.retrieval) {
    if (!e.generation.input.plan) throw new Error('formalization_retrieval_input_mismatch');
    assertFormalizationRetrieval(r.retrieval, e.generation.input.plan, e.generation.input.retrieval!);
  }
  const structured = r.schema === 'theorem-os.formalization-request.v3';
  if (
    (e.schema === 'theorem-os.formalization-evidence.v4') !== (r.reviewMode === 'direct') ||
    (e.schema !== 'theorem-os.formalization-evidence.v4' &&
      ((e.schema === 'theorem-os.formalization-evidence.v3') !== structured ||
        (!structured && (e.schema === 'theorem-os.formalization-evidence.v2') !== Boolean(r.workflow)) ||
        Boolean(e.workflow) !== Boolean(r.workflow) ||
        (e.workflow &&
          e.workflow.schema !==
            (structured
              ? 'theorem-os.formalization-workflow-evidence.v3'
              : 'theorem-os.formalization-workflow-evidence.v2'))))
  )
    throw new Error('formalization_evidence_workflow_version_mismatch');
  if (e.execution !== r.execution || e.modelInvoked !== (r.execution === 'model'))
    throw new Error('formalization_evidence_input_mismatch');
  assertFormalizationCompiledCandidate(formalizationCompiledCandidate(e));
  const targets = e.targets;
  if (e.schema === 'theorem-os.formalization-evidence.v4') {
    assertDirectEvidence(e);
    return;
  }
  const names = targets.map(item => item.name).sort();
  if (
    e.translation.snapshotDigest !== e.snapshotDigest ||
    e.translationDigest !== formalizationDigest(e.translation) ||
    canonicalMathJson(e.translation.targets.map(item => item.name).sort()) !== canonicalMathJson(names)
  )
    throw new Error('formalization_evidence_review_mismatch');
  const reviewInputDigest = assertEvidenceReview(
    e,
    e.review,
    r.workflow ? { planDigest: e.workflow!.plan.digest, reviewerId: r.workflow.reviewers[0]!.id } : undefined,
  );
  if (
    !r.workflow &&
    (canonicalMathJson(e.sessions.map(item => item.role)) !==
      canonicalMathJson(['generate', 'backtranslate', 'compare']) ||
      new Set(e.sessions.map(item => item.threadId)).size !== 3 ||
      e.sessions.some(item => item.model !== r.model || item.effort !== r.effort) ||
      e.generation.input.problemId !== r.problemId ||
      e.generation.input.statement !== r.statement ||
      e.generation.input.environment !== r.environment ||
      e.generation.input.toolchain !== requestEnvironment(r).toolchain ||
      e.generation.input.round !== e.round ||
      e.sessions[0]!.inputDigest !== formalizationDigest(e.generation.input) ||
      e.sessions[0]!.outputDigest !== formalizationDigest(e.generation.output) ||
      canonicalMathJson({ ...e.generation.output, source: eraseFormalizationProofs(e.generation.output.source) }) !==
        canonicalMathJson(e.candidate) ||
      eraseFormalizationProofs(e.candidate.source) !== e.candidate.source ||
      e.sessions[1]!.inputDigest !== e.snapshotDigest ||
      e.sessions[1]!.outputDigest !== e.translationDigest ||
      e.sessions[2]!.inputDigest !== reviewInputDigest ||
      e.sessions[2]!.outputDigest !== formalizationDigest(e.review) ||
      e.generation.input.plan !== undefined ||
      e.generation.input.planDigest !== undefined ||
      e.sessions.some(item => item.reviewerId !== undefined || item.configurationDigest !== undefined))
  )
    throw new Error('formalization_evidence_session_mismatch');
  if (r.workflow) assertWorkflowEvidence(e);
}

function assertDirectEvidence(e: DirectFormalizationEvidence): void {
  const r = e.request,
    generation = e.generation,
    input = generation.input,
    session = e.sessions[0]!;
  if (
    input.problemId !== r.problemId ||
    input.statement !== r.statement ||
    input.environment !== r.environment ||
    input.toolchain !== requestEnvironment(r).toolchain ||
    input.round !== e.round ||
    input.plan !== undefined ||
    input.planDigest !== undefined ||
    input.retrieval !== undefined ||
    input.exemplars !== undefined ||
    canonicalMathJson({ ...generation.output, source: eraseFormalizationProofs(generation.output.source) }) !==
      canonicalMathJson(e.candidate) ||
    eraseFormalizationProofs(e.candidate.source) !== e.candidate.source ||
    session.role !== 'generate' ||
    session.model !== r.model ||
    session.effort !== r.effort ||
    session.reviewerId !== undefined ||
    session.configurationDigest !== undefined ||
    session.inputDigest !== formalizationDigest(input) ||
    session.outputDigest !== formalizationDigest(generation.output)
  )
    throw new Error('formalization_evidence_session_mismatch');
}

function assertEvidenceReview(
  e: ReviewedFormalizationEvidence,
  value: ReviewedFormalizationEvidence['review'],
  reviewer?: { reviewerId: string; planDigest: string },
): string {
  if (e.request.schema === 'theorem-os.formalization-request.v3') {
    const input = formalizationReviewInput(e.request, e.candidate, e.snapshot, e.translation, reviewer);
    const review = assertStructuredSemanticReview(input, value);
    if (review.verdict !== 'approved') throw new Error('formalization_evidence_review_mismatch');
    return formalizationDigest(input);
  }
  const review = formalizationReviewSchema.parse(value);
  if (
    review.inputDigest !== e.inputDigest ||
    review.snapshotDigest !== e.snapshotDigest ||
    review.translationDigest !== e.translationDigest ||
    review.verdict !== 'approved' ||
    review.issues.length ||
    Object.values(review.checks).some(value => !value)
  )
    throw new Error('formalization_evidence_review_mismatch');
  return formalizationDigest({
    inputDigest: e.inputDigest,
    snapshotDigest: e.snapshotDigest,
    translationDigest: e.translationDigest,
    ...reviewer,
  });
}

function assertWorkflowEvidence(e: ReviewedFormalizationEvidence): void {
  const r = e.request,
    w = r.workflow!,
    observed = e.workflow!;
  const fail = () => {
    throw new Error('formalization_workflow_evidence_invalid');
  };
  assertFormalizationPlan(r.statement, observed.plan.output);
  assertFormalizationPlanReady(observed.plan.output);
  assertFormalizationPlanCandidate(observed.plan.output, e.candidate.source, e.candidate.coverage);
  const planInput = observed.plan.input;
  const { model, effort, profile, executable } = r;
  const author = { model, effort, profile, executable, ...(r.agentHarness ? { agentHarness: r.agentHarness } : {}) };
  const configs = [w.planner, author, w.backtranslator, ...w.reviewers];
  if (
    observed.plan.digest !== formalizationDigest(observed.plan.output) ||
    planInput.problemId !== r.problemId ||
    planInput.statement !== r.statement ||
    planInput.environment !== r.environment ||
    planInput.toolchain !== requestEnvironment(r).toolchain ||
    planInput.round !== e.round ||
    (w.maxPlanningRounds > 0 && planInput.planningRound > w.maxPlanningRounds) ||
    e.generation.input.problemId !== r.problemId ||
    e.generation.input.statement !== r.statement ||
    e.generation.input.environment !== r.environment ||
    e.generation.input.toolchain !== planInput.toolchain ||
    e.generation.input.round !== e.round ||
    e.generation.input.planDigest !== observed.plan.digest ||
    canonicalMathJson(e.generation.input.plan) !== canonicalMathJson(observed.plan.output) ||
    canonicalMathJson({ ...e.generation.output, source: eraseFormalizationProofs(e.generation.output.source) }) !==
      canonicalMathJson(e.candidate) ||
    eraseFormalizationProofs(e.candidate.source) !== e.candidate.source ||
    observed.distinctModelConfigurations !== distinctFormalizationModelConfigurations(author, w) ||
    observed.reviews.length !== w.reviewers.length ||
    canonicalMathJson(observed.reviews.map(item => item.reviewerId)) !==
      canonicalMathJson(w.reviewers.map(item => item.id)) ||
    canonicalMathJson(e.review) !== canonicalMathJson(observed.reviews[0]!.review) ||
    e.sessions.length !== 3 + w.reviewers.length ||
    canonicalMathJson(e.sessions.map(item => item.role)) !==
      canonicalMathJson(['plan', 'generate', 'backtranslate', ...w.reviewers.map(() => 'compare')]) ||
    new Set(e.sessions.map(item => item.threadId)).size !== e.sessions.length ||
    e.sessions.some(
      (item, index) =>
        item.model !== configs[index]!.model ||
        item.effort !== configs[index]!.effort ||
        item.configurationDigest !== formalizationModelConfigurationDigest(configs[index]!) ||
        item.reviewerId !== (index >= 3 ? w.reviewers[index - 3]!.id : undefined),
    ) ||
    e.sessions[0]!.inputDigest !== formalizationDigest(planInput) ||
    e.sessions[0]!.outputDigest !== observed.plan.digest ||
    e.sessions[1]!.inputDigest !== formalizationDigest(e.generation.input) ||
    e.sessions[1]!.outputDigest !== formalizationDigest(e.generation.output) ||
    e.sessions[2]!.inputDigest !== e.snapshotDigest ||
    e.sessions[2]!.outputDigest !== e.translationDigest
  )
    return fail();
  for (let index = 0; index < observed.reviews.length; index++) {
    const { reviewerId, review, correspondence } = observed.reviews[index]!;
    let inputDigest: string;
    try {
      inputDigest = assertEvidenceReview(e, review, { planDigest: observed.plan.digest, reviewerId });
    } catch {
      return fail();
    }
    if (
      e.sessions[index + 3]!.inputDigest !== inputDigest ||
      e.sessions[index + 3]!.outputDigest !== formalizationDigest(review)
    )
      return fail();
    if (r.fidelityPolicy) {
      if (!('fidelity' in review) || !review.fidelity || !correspondence) return fail();
      const libraryPack = assertFormalizationLibraryPack(
        r.library,
        [e.candidate.source, review.fidelity.sourceContract!.source],
        'libraryPack' in correspondence ? correspondence.libraryPack : undefined,
      );
      assertFormalizationReferenceResult(
        fidelityReferenceInput(e.snapshot as ReviewStatementSnapshot, review.fidelity, libraryPack),
        correspondence,
        r.environmentDigest,
      );
      if (correspondence.status !== 'established') return fail();
    } else if (correspondence) return fail();
  }
  if (Boolean(w.reference) !== Boolean(observed.reference)) return fail();
  if (w.reference && observed.reference) {
    const libraryPack = assertFormalizationLibraryPack(
      r.library,
      [e.candidate.source, w.reference.source],
      'libraryPack' in observed.reference ? observed.reference.libraryPack : undefined,
    );
    assertFormalizationReferenceResult(
      {
        candidateSource: e.candidate.source,
        referenceSource: w.reference.source,
        environment: r.environment,
        pairs: w.reference.pairs,
        ...(libraryPack ? { libraryPack } : {}),
      },
      observed.reference,
      r.environmentDigest,
    );
    if (observed.reference.status !== 'established') return fail();
  }
}

export function assertFormalizationCompiledCandidate(value: FormalizationCompiledCandidate): void {
  const e = formalizationCompiledCandidateSchema.parse(value),
    r = e.request;
  assertRequestWorkflow(r);
  if (
    e.requestDigest !== formalizationDigest(r) ||
    r.statementSha256 !== mathDigest(r.statement) ||
    !recordedLeanTaskEnvironment(r.environment, r.environmentDigest) ||
    e.inputDigest !== formalizationInputDigest(r, e.candidate) ||
    (r.maxRounds > 0 && e.round > r.maxRounds)
  )
    throw new Error('formalization_evidence_input_mismatch');
  if (hasStructureContext(r.contextProtocol) && e.snapshot.targets.some(item => !item.context.structures))
    throw new Error('formalization_context_missing_structures');
  const targets = assertFormalizationCandidate(r, e.candidate);
  if (
    e.sourceSha256 !== mathDigest(e.candidate.source) ||
    e.snapshot.source !== e.candidate.source ||
    e.snapshot.sourceSha256 !== e.sourceSha256 ||
    e.snapshot.environment !== r.environment ||
    e.snapshot.environmentDigest !== r.environmentDigest ||
    e.snapshotDigest !== formalizationDigest(e.snapshot) ||
    canonicalMathJson(e.targets) !== canonicalMathJson(targets) ||
    canonicalMathJson(e.snapshot.targets.map(({ context: _context, ...item }) => item)) !==
      canonicalMathJson(targets) ||
    (!allowsOmittedLibraryContext(r.contextProtocol) &&
      e.snapshot.targets.some(item => item.context.omitted.length > 0)) ||
    e.compilation.sourceSha256 !== e.sourceSha256 ||
    e.compilation.diagnostics.exitCode !== 0 ||
    e.compilation.diagnostics.timedOut !== false ||
    e.compilation.diagnostics.environmentDigest !== e.compilation.environmentDigest
  )
    throw new Error('formalization_evidence_compilation_mismatch');
  assertCompilationEvidence(e);
}

function assertCompilationEvidence(e: FormalizationCompiledCandidate): void {
  if (nativeProcess) {
    nativeProcess.checkFormalizationCompilation(e);
    const exported = e.compilation.diagnostics.contextExport as { text: string };
    return assertExportedContexts(e, exported.text);
  }
  const diagnostics = e.compilation.diagnostics,
    latest = diagnostics.latest as Record<string, unknown> | undefined;
  const config = requestEnvironment(e.request);
  const query =
    'import Lean\nimport Formalization\n' +
    leanStatementContextCommands(
      e.targets.map(item => ({ id: item.name, name: item.name })),
      [{ module: 'Formalization', file: 'Formalization.lean' }],
      '.lake/formalization-context.json',
      e.request.schema === 'theorem-os.formalization-request.v3'
        ? {
            detailedContext: true,
            ...(e.request.contextProtocol ? { semanticContext: true } : {}),
            ...(hasStructureContext(e.request.contextProtocol) ? { structureContext: true } : {}),
            ...(allowsOmittedLibraryContext(e.request.contextProtocol) ? { boundedLibraryContext: true } : {}),
          }
        : undefined,
    ) +
    '\n';
  const records = diagnostics.artifactRecords as { digest: string; text: string }[] | undefined;
  const references = diagnostics.diagnosticArtifacts as
    { digest: string; sourceDigest: string; environmentDigest: string; captureComplete: boolean }[] | undefined;
  const sourceFiles = latest?.sourceFiles as { file: string; digest: string }[] | undefined;
  const configuration = latest?.configuration as { file: string; digest: string | null }[] | undefined;
  const fail = () => {
    throw new Error('formalization_compilation_evidence_invalid');
  };
  const libraryPack = assertFormalizationLibraryPack(e.request.library, e.candidate.source, diagnostics.libraryPack);
  const expectedSources = new Map([
    ['Formalization.lean', e.sourceSha256],
    ['FormalizationContext.lean', mathDigest(query)],
    ...(libraryPack?.modules.map(module => [module.file, mathDigest(module.source)] as [string, string]) ?? []),
  ]);
  if (
    !latest ||
    latest.schema !== 'theoremos.lean-diagnostics-latest.v1' ||
    latest.authority !== 'advisory-lean-process' ||
    latest.exitCode !== 0 ||
    latest.timedOut !== false ||
    latest.aborted !== false ||
    latest.sourceDigest !== diagnostics.sourceDigest ||
    latest.environmentDigest !== e.compilation.environmentDigest ||
    latest.toolIdentity !== diagnostics.toolIdentity ||
    !hash.safeParse(diagnostics.toolIdentity).success ||
    !Array.isArray(configuration) ||
    configuration.length !== LAKE_CONFIGURATION_FILES.length ||
    configuration.some(
      (item, index) =>
        item.file !== LAKE_CONFIGURATION_FILES[index] ||
        (item.file === '.lake/package-overrides.json' && e.request.environment === 'mathlib'
          ? !hash.safeParse(item.digest).success
          : item.digest !== (config.files[item.file] ? mathDigest(config.files[item.file]!) : null)),
    ) ||
    !sourceFiles ||
    sourceFiles.length !== expectedSources.size ||
    new Set(sourceFiles.map(item => item.file)).size !== sourceFiles.length ||
    sourceFiles.some(item => expectedSources.get(item.file) !== item.digest) ||
    diagnostics.sourceDigest !==
      mathDigest(
        JSON.stringify([
          configuration.map(item => item.digest ?? ''),
          sourceFiles.map(item => [item.file, item.digest]),
        ]),
      ) ||
    !Array.isArray(records) ||
    !records.length ||
    !Array.isArray(references) ||
    records.length !== references.length ||
    new Set(records.map(item => item.digest)).size !== records.length
  )
    return fail();
  for (const record of records) {
    if (typeof record.text !== 'string' || mathDigest(record.text) !== record.digest) return fail();
    const reference = references.find(item => item.digest === record.digest);
    const artifact = JSON.parse(record.text) as Record<string, unknown>;
    if (
      !reference ||
      reference.captureComplete !== true ||
      reference.sourceDigest !== diagnostics.sourceDigest ||
      reference.environmentDigest !== e.compilation.environmentDigest ||
      artifact.schema !== 'theoremos.lean-diagnostics.v1' ||
      artifact.authority !== 'advisory-lean-process' ||
      artifact.sourceCurrent !== true ||
      artifact.exitCode !== 0 ||
      artifact.timedOut !== false ||
      artifact.aborted !== false ||
      artifact.captureComplete !== true ||
      artifact.sourceDigest !== diagnostics.sourceDigest ||
      artifact.environmentDigest !== e.compilation.environmentDigest ||
      artifact.toolIdentity !== diagnostics.toolIdentity ||
      canonicalMathJson(artifact.sourceFiles) !== canonicalMathJson(sourceFiles) ||
      typeof artifact.stdout !== 'string' ||
      typeof artifact.stderr !== 'string' ||
      mathDigest(artifact.stdout) !== artifact.stdoutSha256 ||
      mathDigest(artifact.stderr) !== artifact.stderrSha256
    )
      return fail();
  }
  const exported = diagnostics.contextExport as { path: string; digest: string; text: string } | undefined;
  if (
    !exported ||
    exported.path !== '.lake/formalization-context.json' ||
    typeof exported.text !== 'string' ||
    mathDigest(exported.text) !== exported.digest
  )
    return fail();
  assertExportedContexts(e, exported.text);
}

function assertExportedContexts(e: FormalizationCompiledCandidate, text: string): void {
  const fail = () => {
    throw new Error('formalization_compilation_evidence_invalid');
  };
  const contexts = parseLeanStatementContexts(
    text,
    e.targets.map(item => item.name),
    { boundedLibraryContext: allowsOmittedLibraryContext(e.request.contextProtocol) },
  );
  if (
    e.request.schema === 'theorem-os.formalization-request.v3' &&
    [...contexts.values()].some(context => !context.bindings)
  )
    return fail();
  if (e.request.contextProtocol && [...contexts.values()].some(context => !context.semantic)) return fail();
  if (hasStructureContext(e.request.contextProtocol) && [...contexts.values()].some(context => !context.structures))
    throw new Error('formalization_context_missing_structures');
  if (e.snapshot.targets.some(item => canonicalMathJson(item.context) !== canonicalMathJson(contexts.get(item.name))))
    return fail();
}

export function writeFormalizationArtifact(directory: string, evidence: FormalizationEvidence): string {
  if (nativeProcess) return nativeProcess.writeFormalizationArtifact(directory, canonicalMathJson(evidence));
  assertFormalizationEvidence(evidence);
  const artifact = path.resolve(directory, 'artifact');
  assertMathCanonicalPath(artifact);
  if (fs.existsSync(artifact)) throw new Error('formalization_artifact_exists');
  const staging = path.join(path.resolve(directory), '.artifact-' + crypto.randomUUID());
  fs.mkdirSync(staging, { mode: 0o700 });
  const source = evidence.request.statementOnly
    ? statementOnlySource(evidence.candidate.source)
    : evidence.candidate.source;
  writeMathFrozen(path.join(staging, 'Statement.lean'), source);
  writeMathFrozen(path.join(staging, 'original.txt'), evidence.request.statement);
  writeMathJsonDurable(path.join(staging, 'evidence.json'), evidence, 0o400);
  readFormalizationArtifact(staging);
  fs.renameSync(staging, artifact);
  syncMathDirectory(path.resolve(directory));
  return artifact;
}

export function readFormalizationArtifact(artifact: string): FormalizationEvidence {
  if (nativeProcess) return JSON.parse(nativeProcess.readFormalizationArtifact(artifact));
  artifact = path.resolve(artifact);
  for (const name of ['Statement.lean', 'original.txt', 'evidence.json'])
    assertMathCanonicalPath(path.join(artifact, name));
  const evidence = formalizationEvidenceSchema.parse(
    JSON.parse(readMathText(path.join(artifact, 'evidence.json'), 16_000_000)),
  );
  assertFormalizationEvidence(evidence);
  const source = evidence.request.statementOnly
    ? statementOnlySource(evidence.candidate.source)
    : evidence.candidate.source;
  if (
    readMathText(path.join(artifact, 'Statement.lean'), 128 * 1024) !== source ||
    readMathText(path.join(artifact, 'original.txt'), 256 * 1024) !== evidence.request.statement
  )
    throw new Error('formalization_artifact_changed');
  return evidence;
}

/** Creates only a frozen proof task. Proof search and final S3 acceptance remain the native solver's responsibility. */
export function bootstrapFormalizedProblem(directory: string, options: { libraryPack?: LibraryPack } = {}) {
  if (nativeProcess) return nativeProcess.bootstrapFormalizedProblem(directory, options.libraryPack, process.env);
  const artifact = path.join(directory, 'artifact'),
    evidence = readFormalizationArtifact(artifact);
  if (evidence.request.statementOnly) throw new Error('formalization_statement_only_no_proof_task');
  const compiledLibrary = assertFormalizationLibraryPack(
    evidence.request.library,
    evidence.candidate.source,
    evidence.compilation.diagnostics.libraryPack,
  );
  const libraryPack = options.libraryPack ? parseLibraryPack(options.libraryPack) : compiledLibrary;
  if (
    compiledLibrary?.modules.some(
      module =>
        !libraryPack?.modules.some(installed => installed.file === module.file && installed.source === module.source),
    )
  )
    throw new Error('formalization_library_source_changed');
  const expectedLibrary = libraryPack
    ? {
        digest: libraryPackDigest(libraryPack),
        files: Object.fromEntries(libraryPack.modules.map(module => [module.file, mathDigest(module.source)])),
      }
    : null;
  const workspace = path.join(directory, 'workspace'),
    taskFile = path.join(directory, 'task.md');
  const shortTask =
    'Prove every frozen target of ' +
    evidence.request.problemId +
    '.\nOriginal SHA256: ' +
    evidence.request.statementSha256 +
    '\nFormalization evidence SHA256: ' +
    formalizationDigest(evidence) +
    (evidence.schema === 'theorem-os.formalization-evidence.v4'
      ? '\nStatement check authority: compiler. No independent semantic review was performed. Preserve all definitions, assumptions and target declarations.'
      : '\nStatement review authority: model. Preserve all definitions, assumptions and target declarations.');
  if (!fs.existsSync(workspace)) {
    const staging = path.join(path.resolve(directory), '.workspace-' + crypto.randomUUID());
    const prepared = bootstrapLeanTask(staging, {
      source: evidence.candidate.source,
      task: shortTask,
      environment: evidence.request.environment,
      libraryPack,
    });
    writeMathJsonDurable(path.join(staging, 'active-problem.json'), {
      ...prepared,
      workspaceRoot: workspace,
      projectRoot: path.join(workspace, 'generated/problem'),
      activeProblemPath: path.join(workspace, 'active-problem.json'),
    });
    fs.renameSync(staging, workspace);
    syncMathDirectory(path.resolve(directory));
  }
  const receipt = readLeanTaskReceipt(path.join(workspace, 'active-problem.json'));
  if (
    receipt.contract.formalStatement !== evidence.candidate.source ||
    receipt.contract.informalStatement !== shortTask ||
    receipt.environmentDigest !== evidence.request.environmentDigest ||
    canonicalMathJson(receipt.libraryPack ?? null) !== canonicalMathJson(expectedLibrary)
  )
    throw new Error('formalization_solver_seed_changed');
  const task = shortTask + '\n\nOriginal problem (verbatim):\n\n' + evidence.request.statement + '\n';
  if (fs.existsSync(taskFile)) {
    if (readMathText(taskFile, 300_000) !== task) throw new Error('formalization_solver_task_changed');
  } else {
    const staging = path.join(path.resolve(directory), '.task-' + crypto.randomUUID());
    writeMathFrozen(staging, task);
    fs.renameSync(staging, taskFile);
    syncMathDirectory(path.resolve(directory));
  }
  return {
    artifact,
    workspaceRoot: workspace,
    receiptFile: receipt.activeProblemPath,
    taskFile,
    runArguments: [
      '--workspace',
      workspace,
      '--receipt-file',
      receipt.activeProblemPath,
      '--task-file',
      taskFile,
      '--build-manifest',
      evidence.request.buildManifestRef,
      '--output',
      path.join(directory, 'result.json'),
    ],
  };
}
