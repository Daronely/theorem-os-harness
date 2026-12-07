import path from 'node:path';
import { canonicalMathJson, mathDigest } from '../math/mathRuntimeIo';
import { inspectLeanDeclarations, inspectLeanDeclarationRegions } from '../math/leanSource';
import { maskLeanCommentsAndStrings } from '../math/leanSyntax';
import { originalDeclarationRegions, type SolverProblem } from './problem';

export const DEFAULT_TASK_CONTEXT_BYTES = 512 * 1024;
export const DEFAULT_OPTIONAL_TASK_CONTEXT_BYTES = 64 * 1024;
/** Above this size a source is shown compactly: definition bodies are omitted and the statement is cited, not repeated. */
export const COMPACT_CONTEXT_SOURCE_BYTES = 64 * 1024;
/** A compact source keeps definition bodies up to this size inline. */
const COMPACT_INLINE_BODY_BYTES = 32;
const COMPACT_BODY_MARKER = '\n/- body omitted -/\n';
export type ContextItemKind =
  | 'problem'
  | 'assignment'
  | 'interfaces'
  | 'sources'
  | 'feedback'
  | 'delivery'
  | 'finding'
  | 'history'
  | 'blocker'
  | 'routes'
  | 'continuation'
  | 'statement-review'
  | 'checkpoint'
  | 'groups';
export type ContextOmissionReason =
  | 'budget'
  | 'superseded'
  | 'stale-version'
  | 'duplicate'
  | 'selection-limit'
  | 'advisory-summary-limit'
  | 'advisory-details-by-reference'
  | 'optional-budget'
  | 'encapsulated-private-dependency'
  | 'outside-task-scope';
export type ContextManifest = Readonly<{
  schema: 'theorem-os.task-context.v1';
  evidence: 'recorded-not-replayed';
  maxBytes: number;
  usedBytes: number;
  mandatoryBytes: number;
  maxOptionalBytes: number;
  optionalBytes: number;
  contentDigest: string;
  requiredTaskIds: readonly string[];
  included: readonly { id: string; kind: ContextItemKind; required: boolean; bytes: number }[];
  omitted: readonly { id: string; kind: ContextItemKind; reason: ContextOmissionReason }[];
}>;
export type ContextSection = Readonly<{ id: string; kind: ContextItemKind; text: string; priority?: number }>;
export type ResearchContextInput = Readonly<{
  problem: SolverProblem;
  instructions: string;
  taskText: string;
  feedback?: string;
  checkpoint?: string;
  /** Frozen source projection containing complete context and fixed definitions, with proof bodies omitted. */
  frozenContexts?: Readonly<Record<string, string>>;
  /** An ordinary single solver can read the full source directly in its worktree. */
  soloWorkspace?: boolean;
  maxContextBytes?: number;
  /** Optional hints have their own allowance; exact mathematical contracts never use it. */
  maxOptionalContextBytes?: number;
  mandatory?: readonly ContextSection[];
  optional?: readonly ContextSection[];
}>;
export class TaskContextError extends Error {
  constructor(
    readonly code:
      | 'math_context_missing_required'
      | 'math_context_stale_required'
      | 'math_context_mandatory_overflow'
      | 'math_context_invalid_budget',
    readonly itemId: string,
  ) {
    super(`${code}:${itemId}`);
  }
}

const json = (value: unknown) => JSON.stringify(value);
const section = (id: string, kind: ContextItemKind, title: string, value: unknown): ContextSection => ({
  id,
  kind,
  text: `${title}\n${typeof value === 'string' ? value : json(value)}`,
});
const missing = (id: string): never => {
  throw new TaskContextError('math_context_missing_required', id);
};
const stale = (id: string): never => {
  throw new TaskContextError('math_context_stale_required', id);
};
const present = (value: unknown): value is string => typeof value === 'string' && !!value.trim();
const localName = (name: string) => name.split('.').at(-1);
const sourcePath = (problem: SolverProblem, file: string) =>
  path.posix.join(problem.projectRelative.replaceAll('\\', '/'), file);
/**
 * Preserve source-level variables, scopes, instances and fixed definitions; never copy an existing proof body.
 * A source above COMPACT_CONTEXT_SOURCE_BYTES also omits definition and instance bodies, which stay in the frozen file.
 */
export function frozenSourceContext(problem: SolverProblem, file: string, source: string): string {
  const regions = inspectLeanDeclarationRegions(source),
    originals = problem.declarations[file] ?? [];
  const bytes = Buffer.byteLength(source),
    compact = bytes > COMPACT_CONTEXT_SOURCE_BYTES;
  const masked = compact ? maskLeanCommentsAndStrings(source) : '';
  const matching = originalDeclarationRegions(source, regions);
  if (
    originals.some(original => {
      const found = matching(original);
      return (
        found.length !== 1 ||
        found[0].declarationType !== original.header ||
        (original.body && mathDigest(source.slice(found[0].bodyOffset, found[0].endOffset).trim()) !== original.body)
      );
    })
  )
    return stale(`frozen-source:${file}`);
  const kinds = new Map(inspectLeanDeclarations(source).map(item => [item.startOffset, item.kind]));
  for (const [index, region] of [...regions.entries()].reverse()) {
    const isTarget = problem.targets.some(
      target => target.proofPath === file && localName(target.theoremName) === localName(region.name),
    );
    if (kinds.get(region.startOffset) === 'theorem' || isTarget) {
      // A mutual block can extend a region over the next declaration; a compact cut stops before it.
      const end = compact ? Math.min(region.endOffset, regions[index + 1]?.startOffset ?? Infinity) : region.endOffset;
      source =
        source.slice(0, region.bodyOffset) +
        '\n/- Proof body omitted by the host context compiler. -/\n' +
        source.slice(end);
    } else if (compact) {
      // Structure-instance fields follow `where`; the first `:=` would sit inside them.
      const where = /(?<![\p{L}\p{M}\p{N}_'.?!])where(?![\p{L}\p{M}\p{N}_'.?!])/u.exec(
        masked.slice(region.startOffset, region.bodyOffset),
      );
      const start = where ? region.startOffset + where.index + where[0].length : region.bodyOffset;
      const end = Math.min(region.endOffset, regions[index + 1]?.startOffset ?? Infinity);
      if (Buffer.byteLength(source.slice(start, end)) > COMPACT_INLINE_BODY_BYTES)
        source = source.slice(0, start) + COMPACT_BODY_MARKER + source.slice(end);
    }
  }
  return compact
    ? `/- Host context note: this ${bytes}-byte source is shown compactly. Definition and instance bodies ` +
        `over ${COMPACT_INLINE_BODY_BYTES} bytes appear as "body omitted"; read them with git show COMMIT:PATH from this file's frozen-sources entry. -/\n` +
        source
    : source;
}

/** A large statement that is a frozen file is cited by commit and path instead of being repeated. */
function originalProblemSection(input: ResearchContextInput): ContextSection {
  const { problem } = input,
    statement = problem.contract.formalStatement,
    bytes = Buffer.byteLength(statement);
  const title = `${input.taskText}\n\nOriginal problem:`,
    digest = mathDigest(statement);
  const file =
    bytes > COMPACT_CONTEXT_SOURCE_BYTES && present(problem.baseCommit)
      ? Object.keys(problem.trustedFiles ?? {})
          .sort()
          .find(file => problem.trustedFiles[file] === digest)
      : undefined;
  if (!file) return section('original-problem', 'problem', title, statement);
  return section('original-problem', 'problem', title, {
    commit: problem.baseCommit,
    path: sourcePath(problem, file),
    bytes,
    sha256: digest,
    retrieval: 'Read this large statement in full with git show COMMIT:PATH in this worktree.',
  });
}

function sourceReferences(input: ResearchContextInput, soloWorkspace: boolean) {
  const problem = input.problem;
  if (!present(problem.baseCommit)) return missing('frozen-source-commit');
  if (!problem.declarations || !Array.isArray(problem.ownedFiles)) return missing('frozen-declarations');
  const frozen = problem.frozenFiles ?? {};
  const files = problem.ownedFiles.filter(file => file.endsWith('.lean') && !Object.hasOwn(frozen, file));
  if (soloWorkspace) {
    for (const file of files)
      if (path.posix.basename(file) === 'Solution.lean') return missing(`forbidden-source:${file}`);
    return {
      baseCommit: problem.baseCommit,
      editableLeanFiles: files.map(file => sourcePath(problem, file)),
      retrieval:
        'Read relevant source and imports in this worktree as needed. Use git show COMMIT:PATH for the original bytes.',
    };
  }
  for (const file of files)
    if (typeof input.frozenContexts?.[file] !== 'string') return missing(`frozen-context:${file}`);
  return {
    baseCommit: problem.baseCommit,
    retrieval:
      'Read full proofs and namespace/section/instance context with git show COMMIT:PATH in this isolated worktree. Source references identify immutable content; they grant no proof acceptance.',
    files: files.map(file => {
      const context = input.frozenContexts![file],
        declarations = problem.declarations[file] ?? [];
      return {
        commit: problem.baseCommit,
        path: sourcePath(problem, file),
        contextDigest: problem.sourceStructure?.[file],
        imports: problem.sourceImports?.[file],
        // Large sources already retain every exact header in context. Repeating the
        // full declaration inventory can exhaust the budget before the first turn.
        ...(Buffer.byteLength(context) > COMPACT_CONTEXT_SOURCE_BYTES
          ? {
              declarationsFrom: 'context',
              declarationCount: declarations.length,
              targetDeclarations: declarations.filter(declaration =>
                problem.targets.some(
                  target => target.proofPath === file && localName(target.theoremName) === localName(declaration.name),
                ),
              ),
            }
          : { declarations }),
        context,
      };
    }),
    // Library declarations are listed by the declaration index, not inline.
    ...(Object.keys(frozen).length
      ? {
          libraryFiles: Object.keys(frozen)
            .sort()
            .map(file => ({
              commit: problem.baseCommit,
              path: sourcePath(problem, file),
              digest: frozen[file],
              frozenLibrary: true,
              declarationCount: problem.declarations[file]?.length ?? 0,
            })),
        }
      : {}),
    trustedFiles: Object.entries(problem.trustedFiles ?? {}).map(([file, digest]) => ({
      commit: problem.baseCommit,
      path: sourcePath(problem, file),
      digest,
    })),
  };
}

/** Large frozen contexts already contain their headers; cite the complete order rather than repeating every name. */
function frozenDeclarationOrder(input: ResearchContextInput) {
  return Object.fromEntries(
    Object.entries(input.problem.declarations)
      .filter(([file]) => !Object.hasOwn(input.problem.frozenFiles ?? {}, file))
      .map(([file, declarations]) => {
        const names = declarations.map(declaration => declaration.name),
          context = input.frozenContexts?.[file];
        const byReference = context && Buffer.byteLength(context) > COMPACT_CONTEXT_SOURCE_BYTES;
        return [
          file,
          byReference
            ? {
                encoding: 'frozen-declaration-order-v1',
                commit: input.problem.baseCommit,
                path: sourcePath(input.problem, file),
                declarationCount: names.length,
                orderDigest: mathDigest(canonicalMathJson(names)),
                retrieval:
                  'Read the complete frozen file with git show COMMIT:PATH for its exact declaration order. ' +
                  'The ordered array of declaration names as written (including dotted names and repeated local names) must match ' +
                  'declarationCount and SHA-256(canonicalMathJson(names)) = orderDigest. ' +
                  'Missing or mismatched source is unavailable. ' +
                  'this reference replaces only the duplicate name list and grants no proof acceptance.',
              }
            : names,
        ];
      }),
  );
}

export function compileResearchContext(input: ResearchContextInput): CompiledContext {
  const { problem, soloWorkspace } = input;
  if (
    !present(problem.receiptDigest) ||
    !present(problem.contract?.formalStatement) ||
    !Array.isArray(problem.contract?.assumptions)
  )
    return missing('frozen-problem');
  const mandatory: ContextSection[] = [
    originalProblemSection(input),
    section('original-assumptions', 'problem', 'Frozen assumptions and problem identity:', {
      problemReceiptDigest: problem.receiptDigest,
      ...(soloWorkspace
        ? {}
        : { statementHash: problem.contract.statementHash, leanStatementHash: problem.contract.leanStatementHash }),
      ...(problem.contract.informalStatement === input.taskText
        ? {}
        : { informalStatement: problem.contract.informalStatement }),
      assumptions: problem.contract.assumptions,
    }),
    section(
      'frozen-sources',
      'sources',
      soloWorkspace ? 'Lean sources:' : 'Frozen source context and immutable retrieval references:',
      sourceReferences(input, Boolean(soloWorkspace)),
    ),
  ];
  if (input.feedback)
    mandatory.push(
      section(
        'current-feedback',
        'feedback',
        'Current host feedback (preserve the frozen original problem):',
        input.feedback,
      ),
    );
  if (!soloWorkspace)
    mandatory.push(
      section('declaration-order', 'sources', 'Frozen declaration order by file:', frozenDeclarationOrder(input)),
    );
  const targets = soloWorkspace
    ? problem.targets.map(({ proofPath, theoremName }) => ({ proofPath, theoremName }))
    : problem.targets;
  mandatory.push(section('original-targets', 'problem', 'Original targets:', targets), ...(input.mandatory ?? []));
  const optional: ContextSection[] = [];
  if (input.checkpoint) {
    mandatory.push(
      section(
        'checkpoint-source',
        'sources',
        'Complete current research checkpoint source (advisory, not proof acceptance):',
        {
          path: 'RESEARCH.md',
          bytes: Buffer.byteLength(input.checkpoint),
          digest: mathDigest(input.checkpoint),
          retrieval:
            'If the checkpoint section is omitted for budget, read worktree-root RESEARCH.md before continuing the argument. ' +
            'Require the recorded byte length and UTF-8 SHA-256 to match; otherwise report that the saved checkpoint is unavailable. Resume from its attempted methods, exact results and evidence locations, scoped negative searches, and precise unresolved next inference; retain these before the next checkpoint or context rotation. Recheck claims in Lean and reopen a negatively searched scope only with a relevant changed input or genuinely different mathematical method.',
        },
      ),
    );
    optional.push({
      ...section(
        'checkpoint',
        'checkpoint',
        'Current research checkpoint (advisory; recheck claims in Lean):',
        input.checkpoint,
      ),
      priority: 5,
    });
  }
  optional.push(...(input.optional ?? []));
  return compileContextSections({
    instructions: input.instructions,
    mandatory,
    optional: optional.sort((a, b) => (a.priority ?? 20) - (b.priority ?? 20)),
    maxContextBytes: input.maxContextBytes,
    maxOptionalContextBytes: input.maxOptionalContextBytes,
    inlineManifest: !soloWorkspace,
  });
}

export type CompiledContext = Readonly<{ message: string; manifest: ContextManifest }>;

/** Compile a same-thread dispatch with the same budget and manifest rules as a full task context. */
export function compileContextSections(
  input: Readonly<{
    instructions: string;
    mandatory: readonly ContextSection[];
    optional?: readonly ContextSection[];
    omitted?: ContextManifest['omitted'];
    requiredTaskIds?: readonly string[];
    maxContextBytes?: number;
    maxOptionalContextBytes?: number;
    /** Custom M4 prompts may have their own wire format; their manifest still lives in CONTEXT-MANIFEST.json. */
    inlineManifest?: boolean;
  }>,
): CompiledContext {
  const maxBytes = input.maxContextBytes ?? DEFAULT_TASK_CONTEXT_BYTES;
  const maxOptionalBytes = input.maxOptionalContextBytes ?? DEFAULT_OPTIONAL_TASK_CONTEXT_BYTES;
  if (!Number.isSafeInteger(maxBytes) || maxBytes <= 0)
    throw new TaskContextError('math_context_invalid_budget', 'maxContextBytes');
  if (!Number.isSafeInteger(maxOptionalBytes) || maxOptionalBytes < 0)
    throw new TaskContextError('math_context_invalid_budget', 'maxOptionalContextBytes');
  return compileSections(
    input.instructions,
    input.mandatory,
    input.optional ?? [],
    [...(input.omitted ?? [])],
    input.requiredTaskIds ?? [],
    maxBytes,
    maxOptionalBytes,
    input.inlineManifest,
  );
}

function compileSections(
  instructions: string,
  mandatory: readonly ContextSection[],
  optional: readonly ContextSection[],
  initialOmissions: ContextManifest['omitted'][number][],
  requiredTaskIds: readonly string[],
  maxBytes: number,
  maxOptionalBytes: number,
  embedManifest = true,
) {
  const selected: ContextSection[] = [];
  const omissionReasons = new Map<string, ContextOmissionReason>();
  const instructionsBytes = Buffer.byteLength(instructions);
  const optionalBytes = (items: readonly ContextSection[]) =>
    items.reduce((total, item) => total + Buffer.byteLength(item.text) + 2, 0);
  const render = (selected: readonly ContextSection[], mandatoryBytes?: number) => {
    const included = [
      ...mandatory.map(item => ({ ...item, required: true })),
      ...selected.map(item => ({ ...item, required: false })),
    ];
    const content = included.map(item => item.text).join('\n\n');
    const includedIds = new Set(selected.map(item => item.id));
    const manifest: { -readonly [K in keyof ContextManifest]: ContextManifest[K] } = {
      schema: 'theorem-os.task-context.v1',
      evidence: 'recorded-not-replayed',
      maxBytes,
      usedBytes: 0,
      mandatoryBytes: mandatoryBytes ?? 0,
      maxOptionalBytes,
      optionalBytes: optionalBytes(selected),
      contentDigest: mathDigest(json({ instructions, message: content })),
      requiredTaskIds,
      included: included.map(item => ({
        id: item.id,
        kind: item.kind,
        required: item.required,
        bytes: Buffer.byteLength(item.text),
      })),
      omitted: [
        ...initialOmissions,
        ...optional
          .filter(item => !includedIds.has(item.id))
          .map(item => ({ id: item.id, kind: item.kind, reason: omissionReasons.get(item.id) ?? ('budget' as const) })),
      ],
    };
    if (!embedManifest) {
      manifest.usedBytes = instructionsBytes + Buffer.byteLength(content);
      manifest.mandatoryBytes = mandatoryBytes ?? manifest.usedBytes;
      return { message: content, manifest };
    }
    const omissionPreview =
      manifest.omitted.length <= 16
        ? undefined
        : {
            omitted: manifest.omitted.slice(0, 16),
            omissionSet: {
              selection: 'bounded-preview',
              count: manifest.omitted.length,
              digest: mathDigest(canonicalMathJson(manifest.omitted)),
              reference: { path: 'CONTEXT-MANIFEST.json', field: 'omitted' },
              retrieval:
                'Read the full manifest file; require matching contentDigest, omitted count and canonical JSON SHA-256. ' +
                'Inline omissions are a preview.',
            },
          };
    let message: string;
    do {
      // Large audit inventories already live in the durable worker manifest. Keep the
      // byte accounting and omission preview inline without repeating section metadata.
      const { included: _included, requiredTaskIds: _requiredTaskIds, ...summary } = manifest;
      const inlineManifest = omissionPreview
        ? { ...summary, manifestRef: 'CONTEXT-MANIFEST.json', ...omissionPreview }
        : manifest;
      message = content + '\n\nContext compilation manifest:\n' + json(inlineManifest);
      const usedBytes = instructionsBytes + Buffer.byteLength(message);
      if (usedBytes === manifest.usedBytes) break;
      manifest.usedBytes = usedBytes;
      if (mandatoryBytes === undefined) manifest.mandatoryBytes = usedBytes;
    } while (true);
    return { message, manifest };
  };
  const mandatoryResult = () => {
    const result = render([]);
    if (result.manifest.usedBytes > maxBytes)
      throw new TaskContextError('math_context_mandatory_overflow', `${result.manifest.usedBytes}>${maxBytes}`);
    return result;
  };
  if (!optional.length) return mandatoryResult();
  if (!embedManifest) {
    const mandatoryBytes = instructionsBytes + Buffer.byteLength(mandatory.map(item => item.text).join('\n\n'));
    if (mandatoryBytes > maxBytes)
      throw new TaskContextError('math_context_mandatory_overflow', `${mandatoryBytes}>${maxBytes}`);
    let usedBytes = mandatoryBytes;
    let usedOptionalBytes = 0;
    for (const item of optional) {
      const bytes = Buffer.byteLength(item.text);
      const messageBytes = bytes + (mandatory.length || selected.length ? 2 : 0);
      if (usedBytes + messageBytes > maxBytes) omissionReasons.set(item.id, 'budget');
      else if (usedOptionalBytes + bytes + 2 > maxOptionalBytes) omissionReasons.set(item.id, 'optional-budget');
      else {
        selected.push(item);
        usedBytes += messageBytes;
        usedOptionalBytes += bytes + 2;
      }
    }
    return render(selected, mandatoryBytes);
  }
  let mandatoryBytes = mandatoryResult().manifest.usedBytes;
  for (const item of optional) {
    const candidate = render([...selected, item], mandatoryBytes);
    if (candidate.manifest.usedBytes > maxBytes) omissionReasons.set(item.id, 'budget');
    else if (candidate.manifest.optionalBytes > maxOptionalBytes) omissionReasons.set(item.id, 'optional-budget');
    else selected.push(item);
  }
  // Final omission reasons can enlarge the manifest; retain the hard byte boundary after recording them.
  mandatoryBytes = mandatoryResult().manifest.usedBytes;
  let result = render(selected, mandatoryBytes);
  while (result.manifest.usedBytes > maxBytes && selected.length) {
    omissionReasons.set(selected.pop()!.id, 'budget');
    mandatoryBytes = mandatoryResult().manifest.usedBytes;
    result = render(selected, mandatoryBytes);
  }
  return result;
}
