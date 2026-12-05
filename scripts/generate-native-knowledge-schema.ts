// Preserve the same optional fields, normalizations and ordered shapes when reading old catalogs.
import fs from 'node:fs';
import { fileURLToPath } from 'node:url';
import { z } from 'zod';
import { evaluationObservationSchema, structuredReviewReplaySchema } from '../src/math/formalizationReviewV2';
import {
  structuredSemanticReviewSchema,
  taskPreservingSemanticReviewSchema,
} from '../src/math/formalizationSemanticReview';
import { formalizationTranslationSchema } from '../src/math/formalization';
import { leanStatementSemanticSchema } from '../src/math/leanStatementSemantic';
import { leanStatementStructuresSchema } from '../src/math/leanStatementContext';
import {
  stateSchema as evalReviewState1,
  receiptSchema as evalReviewReceipt1,
} from '../src/solver/formalizationReview';
import {
  stateSchema as evalReviewState2,
  receiptSchema as evalReviewReceipt2,
  roleReceiptSchema as evalRoleReceipt,
} from '../src/solver/formalizationReviewV2';
import { stateSchema as authorState } from '../src/solver/formalization';
import { stateSchema as explanationState } from '../src/solver/informalization';
import { informalizationOutlineSchema } from '../src/math/informalizationExtraction';
import { formalizationSemanticReviewSchema } from '../src/math/formalizationReview';
import {
  bundleSchema as evalBundle,
  indexSchema as evalIndex,
  formalizationEvaluationDecisionFileSchema as evalDecisions,
  formalizationEvaluationNormalizedCaseSchema as evalNormalized,
  formalizationEvaluationReviewerInputSchema as evalInput,
  proofNetVerifRowSchema as evalProofnet,
  prepareOptionsSchema as evalOptions,
} from '../src/math/formalizationEvaluation';
import { formalizationAdjudicationsSchema as evalAdjudications } from '../src/math/formalizationAdjudication';
import { formalizationExemplarCorpusSchema } from '../src/math/formalizationExemplars';
import { formalizationReviewConfigurationSchema } from '../src/math/formalizationWorkflow';
import {
  informalizationRequestSchema,
  informalizationEvidenceSchema,
  informalizationWriterOutputSchemaFor,
  informalizationAuditOutputSchema,
  informalizationAlignedAuditOutputSchema,
  informalizationOutlinedAuditOutputSchema,
  informalizationOutlinedAlignedAuditOutputSchema,
} from '../src/math/informalization';
import {
  directFormalizationEvidenceSchema,
  formalizationCompiledCandidateSchema,
  formalizationRequestSchema,
  reviewedFormalizationEvidenceSchema,
} from '../src/math/formalization';
import { transformation as referenceTransformation2 } from '../src/math/formalizationReferenceV3';
import { transformation as referenceTransformation3 } from '../src/math/formalizationReferenceV4';
import {
  formalizationReferenceResultSchema,
  transformation as referenceTransformation4,
  transformationV6 as referenceTransformation6,
} from '../src/math/formalizationReference';
import { theoremKnowledgeEntrySchema, libraryKnowledgeAuthorizationSchema } from '../src/solver/theoremKnowledge';
import { knowledgeRouteFindingSchema } from '../src/solver/theoremKnowledgeFindings';
import { acceptedManifest, localEvidence } from '../src/solver/theoremKnowledgeAccepted';
import { declarationArtifactSchema, segmentSchema, segmentedManifestSchema } from '../src/solver/declarationArtifacts';
import { MAX_LEAN_EXPECTED_TYPE_BYTES } from '../src/math/leanSyntax';
import { deliverySchema } from '../src/solver/agentTeamProof';
import { researchSourceUseSchema } from '../src/solver/researchReferences';
import { mathematicalGapSchema } from '../src/solver/mathematicalGapContract';
import {
  manifestSchema as releaseManifest,
  librarySchema as releaseLibrary,
  verificationSchema as releaseVerification,
  declarationSchema as releaseDeclaration,
} from '../src/math/libraryRelease';
import { configSchema as hostConfig, lockSchema as hostLock, derivedSchema } from '../src/math/libraryHostConfig';
import { libraryTaskPolicySchema as hostPolicy, effectiveLibraryBindingSchema } from '../src/math/libraryEffectivePack';

import { leanTaskReceiptSchema, leanTaskSeedSchema } from '../src/math/leanTask';
import { cliConfigurationSchema, cliArgument, cliFieldPointer } from '../src/runtime/cliConfiguration';
import { autoLibraryDemandSchema } from '../src/solver/autoLibraryDemand';
import { autoRequestSchema, autoStateSchema } from '../src/solver/autoLibrary';
import { autoRecordFields, liveUsageStateSchema, liveKnowledgeUseSchema } from '../src/math/autoLibrary';
import { enrichmentFileName, enrichmentSchema } from '../src/solver/theoremKnowledgeEnrichment';
import { legacyBindingSchema, legacySummarySchema } from '../src/math/libraryLegacyBinding';

const nodes: unknown[][] = [],
  index = new Map<string, number>();
const bytes: Record<string, number> = {
  'entry.elaboration.fullType': 2000000,
  'entry.elaboration.statementContext.type': 24000,
  'entry.elaboration.statementContext.constants[].type': 8000,
  'entry.elaboration.statementContext.constants[].definition': 12000,
};
function encode(schema: z.ZodTypeAny, path: string): number {
  const d = schema._def;
  let node: unknown[];
  switch (d.typeName) {
    case 'ZodObject':
      node = [
        'object',
        Object.fromEntries(
          Object.entries(d.shape() as Record<string, z.ZodTypeAny>).map(([key, value]) => [
            key,
            encode(value, path + '.' + key),
          ]),
        ),
        d.unknownKeys,
      ];
      break;
    case 'ZodRecord':
      node = ['record', encode(d.keyType, path + '.key'), encode(d.valueType, path + '.value')];
      break;
    case 'ZodDiscriminatedUnion':
      node = [
        'discriminator',
        d.discriminator,
        Object.fromEntries([...d.optionsMap].map(([k, v]) => [k, encode(v, path)])),
      ];
      break;
    case 'ZodArray':
      node = [
        'array',
        encode(d.type, path + '[]'),
        d.exactLength?.value ?? d.minLength?.value ?? 0,
        d.exactLength?.value ?? d.maxLength?.value ?? null,
      ];
      break;
    case 'ZodDefault':
      node = ['default', d.defaultValue(), encode(d.innerType, path)];
      break;
    case 'ZodNullable':
    case 'ZodOptional':
      node = [d.typeName === 'ZodOptional' ? 'optional' : 'nullable', encode(d.innerType, path)];
      break;
    case 'ZodUnion':
      node = ['union', d.options.map((option: z.ZodTypeAny) => encode(option, path))];
      break;
    case 'ZodLiteral':
      node = ['literal', d.value];
      break;
    case 'ZodBoolean':
      node = ['boolean'];
      break;
    case 'ZodUnknown':
    case 'ZodAny':
      node = ['unknown'];
      break;
    case 'ZodUndefined':
      node = ['never'];
      break;
    case 'ZodNever':
    case 'ZodNull':
      node = [d.typeName.slice(3).toLowerCase()];
      break;
    case 'ZodEnum':
      node = ['enum', d.values];
      break;
    case 'ZodString':
    case 'ZodNumber':
      node = [
        d.typeName === 'ZodString' ? 'string' : 'number',
        d.checks.map((c: { kind: string; value?: number; regex?: RegExp; inclusive?: boolean }) => {
          if (c.kind === 'startsWith') return ['startsWith', c.value];
          if (c.kind === 'regex') return ['regex', c.regex!.source.replaceAll('\\/', '/')];
          if (c.kind === 'min' || c.kind === 'max') return [c.kind, c.value, c.inclusive !== false];
          if (c.kind === 'datetime')
            return [
              'regex',
              z.datetimeRegex(c as Parameters<typeof z.datetimeRegex>[0]).source.replaceAll('\\d', '[0-9]'),
            ];
          if (['int', 'trim', 'uuid', 'url'].includes(c.kind)) return [c.kind];
          throw new Error('Unsupported knowledge check ' + c.kind);
        }),
      ];
      break;
    case 'ZodEffects':
      if (['artifact.declaration.type', 'delivery.declarations[].type'].includes(path)) {
        node = ['declaration-type', MAX_LEAN_EXPECTED_TYPE_BYTES];
        break;
      }
      if (path.startsWith('formalEvidence.') && path.endsWith('.libraryPack') && d.effect.type === 'transform') {
        node = ['reference-library-pack'];
        break;
      }
      if (d.effect.type !== 'refinement') throw new Error('Unexpected effect ' + path);
      if (['informalEvidence.state.sessions[].workspace', 'informalEvidence.state.outline.file'].includes(path)) {
        node = ['formal-refinement', 'relative-path', encode(d.schema, path)];
        break;
      }
      if (
        path === 'formalEvidence.state.sessions[].workspace' ||
        path === 'formalEvidence.state.sessions[].requestUsageAccounting' ||
        path === 'informalEvidence.state.sessions[].requestUsageAccounting'
      ) {
        node = [
          'formal-refinement',
          path.endsWith('.workspace') ? 'relative-path' : 'request-accounting',
          encode(d.schema, path),
        ];
        break;
      }
      if (path.startsWith('eval')) {
        const child = encode(d.schema, path);
        if (path === 'evalDecisions' || path === 'evalDecisions.decisions[]')
          node = ['eval-refinement', path === 'evalDecisions' ? 'decisions' : 'observation', child];
        else if (
          d.schema._def.typeName === 'ZodString' &&
          /\.(?:original|header|candidate|reference|nl_statement|lean4_src_header|lean4_formalization|lean4_prediction)$/u.test(
            path,
          )
        )
          node = ['eval-refinement', 'source', child];
        else node = ['formal-refinement', 'text', child];
      } else if (
        path.startsWith('informalEvidence.') ||
        path.startsWith('informalWriter.') ||
        path.startsWith('informalAudit.')
      ) {
        if (d.schema._def.typeName !== 'ZodString') throw new Error('Unexpected explanation refinement ' + path);
        node = [
          'formal-refinement',
          path === 'informalEvidence.target' || path === 'informalEvidence.sources[].module' ? 'simple-name' : 'text',
          encode(d.schema, path),
        ];
      } else if (path.startsWith('informalizationRequest.')) {
        const terminal = path.split('.').at(-1);
        const kind =
          terminal === 'statement'
            ? 'original'
            : ['target', 'rootModule', 'module'].includes(terminal!)
              ? 'lean-name'
              : 'text';
        node = ['formal-refinement', kind, encode(d.schema, path)];
      } else if (path.startsWith('formalEvidence.')) {
        const child = encode(d.schema, path);
        const context = 'formalEvidence.snapshot.targets[].context.';
        if (path === 'formalEvidence.request.library.file') node = ['formal-refinement', 'absolute', child];
        else if (path === 'formalEvidence.request.library.modules[].file')
          node = ['formal-refinement', 'library-file', child];
        else if (path === 'formalEvidence.request.retrieval.workspace')
          node = ['formal-refinement', 'resolved-path', child];
        else if (path.includes('.retrieval.')) {
          if (path.endsWith('.query')) node = ['bytes', 256, child];
          else if (path.endsWith('.sourceFile')) node = ['formal-refinement', 'package-file', child];
          else if (path.endsWith('.type')) node = ['formal-refinement', 'full-type', child];
          else if (path.endsWith('.name')) return child;
          else throw new Error('Unknown formalization retrieval refinement ' + path);
        } else if (
          (path.includes('.fidelity.') && /\.(?:targetName|candidateTarget|referenceTarget)$/u.test(path)) ||
          (!path.startsWith('formalEvidence.request.') &&
            /\.(?:reference|correspondence)\./u.test(path) &&
            /\.(?:candidateTarget|referenceTarget|proofDeclaration)$/u.test(path))
        ) {
          node = ['formal-refinement', 'simple-name', child];
        } else if (path.includes('.exemplars')) node = ['formal-refinement', 'text', child];
        else if (path === context + 'semantic') node = ['formal-refinement', 'semantic', child];
        else if (path === context + 'structures') node = ['formal-refinement', 'structures', child];
        else if (path === context + 'structures.entries[].fields[].type')
          node = ['formal-refinement', 'field-type', child];
        else if (path === context + 'semantic.localMeaningClosure[]') node = ['formal-refinement', 'meaning', child];
        else if (path.startsWith(context + 'semantic.') && d.schema._def.typeName === 'ZodAny')
          node = ['formal-refinement', 'expression', child];
        else if (d.schema._def.typeName === 'ZodObject' && path.endsWith('.review'))
          node = ['formal-refinement', 'structured-review', child];
        else if (
          d.schema._def.typeName === 'ZodObject' &&
          (path === 'formalEvidence.sessions[]' || path.endsWith('.plan') || path.endsWith('.plan.output'))
        )
          node = ['formal-refinement', path === 'formalEvidence.sessions[]' ? 'session' : 'plan', child];
        else if (d.schema._def.typeName === 'ZodString') {
          const plan = /\.plan(?:\.output)?\./u.test(path);
          const kind =
            path.endsWith('targetNames[]') || path.endsWith('leanNames[]')
              ? 'lean-name'
              : path.endsWith('.statement') || path.endsWith('.spans[].text')
                ? 'original'
                : plan
                  ? 'plan-text'
                  : 'text';
          node = ['formal-refinement', kind, child];
        } else throw new Error('Unknown formalization refinement ' + path);
      } else if (schema === cliFieldPointer) node = ['cli-pointer', encode(d.schema, path)];
      else if (schema === cliArgument) node = ['no-nul', encode(d.schema, path)];
      else if (path === 'autoRequest.demand') node = ['auto-demand', encode(d.schema, path)];
      else if (path === 'autoRequest.demand.lemmaRequests[]') node = ['auto-lemma'];
      else if (schema === enrichmentFileName) node = ['enrichment-path', false, encode(d.schema, path)];
      else if (path === 'enrichment.records[].roots[].modules[].sourceRoot')
        node = ['enrichment-path', true, encode(d.schema, path)];
      else if (
        path.startsWith('enrichment.records[].collection.roots[].') &&
        Object.hasOwn(bytes, path.replace('enrichment.records[].collection.roots[].', 'entry.elaboration.'))
      )
        node = [
          'bytes',
          bytes[path.replace('enrichment.records[].collection.roots[].', 'entry.elaboration.')],
          encode(d.schema, path),
        ];
      else if (Object.hasOwn(bytes, path)) node = ['bytes', bytes[path], encode(d.schema, path)];
      else if (['artifact.declaration.file', 'delivery.declarations[].file'].includes(path))
        node = ['declaration-file', encode(d.schema, path)];
      else if (['artifact.declaration.name', 'delivery.declarations[].name'].includes(path))
        node = ['lean-name', encode(d.schema, path)];
      else if (path === 'manifest[].source_sha256') node = ['record-count', 1, 4096, encode(d.schema, path)];
      else if (
        path.endsWith('mathematicalGap.nextCheck.execution.checkpoint.path') ||
        path === 'autoRequest.demand.gap.nextCheck.execution.checkpoint.path'
      )
        node = ['no-nul', encode(d.schema, path)];
      else if (path === 'legacySummary.sanity') node = ['record-count', 1, null, encode(d.schema, path)];
      else if (
        ['legacySummary.replay.selfTest.leanchecker.exit', 'legacySummary.replay.selfTest.nanoda.exit'].includes(path)
      )
        node = ['nonzero', encode(d.schema, path)];
      else throw new Error('Unknown refinement ' + path);
      break;
    default:
      throw new Error('Unsupported knowledge schema ' + d.typeName);
  }
  const key = JSON.stringify(node);
  if (index.has(key)) return index.get(key)!;
  const id = nodes.push(node) - 1;
  index.set(key, id);
  return id;
}
const roots = {
  evalBundle: encode(evalBundle, 'evalBundle'),
  evalIndex: encode(evalIndex, 'evalIndex'),
  evalDecisions: encode(evalDecisions, 'evalDecisions'),
  evalNormalized: encode(evalNormalized, 'evalNormalized'),
  evalInput: encode(evalInput, 'evalInput'),
  evalProofnet: encode(evalProofnet, 'evalProofnet'),
  evalOptions: encode(evalOptions, 'evalOptions'),
  evalAdjudications: encode(evalAdjudications, 'evalAdjudications'),
  hostDerived: encode(derivedSchema, 'hostDerived'),
  legacyBinding: encode(legacyBindingSchema, 'legacyBinding'),
  legacySummary: encode(legacySummarySchema, 'legacySummary'),
  releaseManifest: encode(releaseManifest, 'releaseManifest'),
  releaseLibrary: encode(releaseLibrary, 'releaseLibrary'),
  releaseVerification: encode(releaseVerification, 'releaseVerification'),
  releaseDeclaration: encode(releaseDeclaration, 'releaseDeclaration'),
  hostConfig: encode(hostConfig, 'hostConfig'),
  hostLock: encode(hostLock, 'hostLock'),
  hostPolicy: encode(hostPolicy, 'hostPolicy'),
  cliConfiguration: encode(cliConfigurationSchema, 'cliConfiguration'),
  autoDemand: encode(autoLibraryDemandSchema, 'autoRequest.demand'),
  autoRequest: encode(autoRequestSchema, 'autoRequest'),
  autoState: encode(autoStateSchema, 'autoState'),
  autoRecord: encode(autoRecordFields, 'autoRecord'),
  autoLiveState: encode(liveUsageStateSchema, 'autoLiveState'),
  autoKnowledgeUse: encode(liveKnowledgeUseSchema, 'autoKnowledgeUse'),
  enrichment: encode(enrichmentSchema, 'enrichment'),
  gap: encode(mathematicalGapSchema, 'mathematicalGap'),
  sourceUses: encode(z.array(researchSourceUseSchema).max(32), 'sourceUses'),
  delivery: encode(deliverySchema, 'delivery'),
  artifact: encode(declarationArtifactSchema, 'artifact'),
  artifactHead: encode(segmentedManifestSchema, 'head'),
  artifactSegment: encode(segmentSchema, 'segment'),
  manifest: encode(acceptedManifest, 'manifest'),
  localEvidence: encode(localEvidence, 'localEvidence'),
  entry: encode(theoremKnowledgeEntrySchema, 'entry'),
  finding: encode(knowledgeRouteFindingSchema, 'finding'),
  effectiveLibraryBinding: encode(effectiveLibraryBindingSchema, 'effectiveLibraryBinding'),
  leanTaskReceipt: encode(leanTaskReceiptSchema, 'leanTaskReceipt'),
  leanTaskSeed: encode(leanTaskSeedSchema, 'leanTaskSeed'),
  authorization: encode(libraryKnowledgeAuthorizationSchema, 'auth'),
  evalStructuredReplay: encode(structuredReviewReplaySchema, 'evalStructuredReplay'),
  evalReviewedOutput: encode(
    structuredSemanticReviewSchema.innerType(),
    'formalEvidence.workflow.reviews[].review.object',
  ),
  evalFidelityOutput: encode(
    taskPreservingSemanticReviewSchema.innerType(),
    'formalEvidence.workflow.reviews[].review.object',
  ),
  evalTranslation: encode(formalizationTranslationSchema, 'formalEvidence.translation'),
  evalObservation: encode(evaluationObservationSchema, 'evalObservation'),
  evalKernel: encode(leanStatementSemanticSchema, 'formalEvidence.snapshot.targets[].context.semantic'),
  evalStructures: encode(leanStatementStructuresSchema, 'formalEvidence.snapshot.targets[].context.structures'),
  evalReviewState1: encode(evalReviewState1, 'evalReviewState1'),
  evalReviewState2: encode(evalReviewState2, 'evalReviewState2'),
  evalReviewReceipt1: encode(evalReviewReceipt1, 'evalReviewReceipt1'),
  evalReviewReceipt2: encode(evalReviewReceipt2, 'evalReviewReceipt2'),
  evalRoleReceipt: encode(evalRoleReceipt, 'evalRoleReceipt'),
  evalLegacyOutput: encode(formalizationSemanticReviewSchema.innerType(), 'evalLegacyOutput'),
  referenceReceipt: encode(formalizationReferenceResultSchema, 'formalEvidence.workflow.reference'),
  referenceTransformation2: encode(referenceTransformation2, 'referenceTransformation2'),
  referenceTransformation3: encode(referenceTransformation3, 'referenceTransformation3'),
  referenceTransformation4: encode(referenceTransformation4, 'referenceTransformation4'),
  referenceTransformation6: encode(referenceTransformation6, 'referenceTransformation6'),
  formalEvidence: encode(reviewedFormalizationEvidenceSchema, 'formalEvidence'),
  directEvidence: encode(directFormalizationEvidenceSchema, 'formalEvidence'),
  compiledFormalization: encode(formalizationCompiledCandidateSchema, 'formalEvidence'),
  formalizationCorpus: encode(formalizationExemplarCorpusSchema.innerType(), 'formalEvidence.request.exemplars'),
  formalizationReviewConfig: encode(formalizationReviewConfigurationSchema, 'formalEvidence.request.workflow'),
  formalizationState: encode(authorState, 'formalEvidence.state'),
  formalizationRequest: encode(formalizationRequestSchema, 'formalEvidence.request'),
  informalEvidence: encode(informalizationEvidenceSchema, 'informalEvidence'),
  informalOutline: encode(informalizationOutlineSchema, 'informalEvidence.outline'),
  informalizationState: encode(explanationState, 'informalEvidence.state'),
  ...Object.fromEntries(
    [undefined, 'lean-phrase-alignment-v2' as const].flatMap(alignment =>
      [undefined, 'proof-outline-v1' as const].flatMap(outline => {
        const suffix = (alignment ? 'Aligned' : '') + (outline ? 'Outlined' : '');
        const audit = outline
          ? alignment
            ? informalizationOutlinedAlignedAuditOutputSchema
            : informalizationOutlinedAuditOutputSchema
          : alignment
            ? informalizationAlignedAuditOutputSchema
            : informalizationAuditOutputSchema;
        return [
          [
            'informalWriter' + suffix,
            encode(informalizationWriterOutputSchemaFor(alignment, outline), 'informalWriter'),
          ],
          ['informalAudit' + suffix, encode(audit, 'informalAudit')],
        ];
      }),
    ),
  ),
  informalizationRequest: encode(informalizationRequestSchema, 'informalizationRequest'),
};
const file = fileURLToPath(new URL('../rust/library/src/knowledge/schema.json', import.meta.url));
const text = JSON.stringify({ roots, nodes }) + '\n';
if (process.argv.includes('--check')) {
  if (fs.readFileSync(file, 'utf8') !== text)
    throw new Error('Regenerate knowledge schema with bun scripts/generate-native-knowledge-schema.ts');
} else fs.writeFileSync(file, text);
