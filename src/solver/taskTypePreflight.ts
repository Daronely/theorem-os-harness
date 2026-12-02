import fs from 'node:fs';
import path from 'node:path';
import {
  assertMathConstructionSources,
  LAKE_CONFIGURATION_FILES as configs,
  mathLocalModuleBuildOrder,
} from '../math/mathConstructionSources';
import {
  canonicalMathJson,
  mathArtifactCurrent as artifactCurrent,
  mathDigest,
  readMathFile,
} from '../math/mathRuntimeIo';
import {
  inspectLeanDeclarationRegions,
  inspectScopedLeanDeclarations,
  leanDeclarationContextCommands,
} from '../math/leanSource';
import {
  leanScopeCommands,
  leanScopeNamespace,
  maskLeanCommentsAndStrings,
  updateLeanScopes,
  type LeanScope,
} from '../math/leanSyntax';
import { checkLeanType, leanTypeDiagnosticProjection } from '../math/leanTypeDiagnostics';
import { formalVerificationToolIdentity } from '../math/verifier';
import { renderLeanDiagnosticMessage } from '../math/leanDiagnosticMessages';
import type { KnowledgeContextSnapshot } from './knowledgeContext';
import { proofReuseEnvironment } from './proofReuse';
import type { SolverProblem } from './problem';
import { taskVersion, type CooperativeTask } from './tasks';
import { taskTypeContractError } from './taskTypeContract';

export type TaskTypePreflight = {
  status: 'elaborated' | 'invalid' | 'deferred' | 'unavailable';
  inputDigest: string;
  reason: string;
  taskDigest: string;
  context?: string;
  type?: string;
  artifact?: { path: string; digest: string };
  evidence: 'advisory-type-elaboration';
  proofAcceptance: 'not-assessed';
  projectionReuse?: {
    originInputDigest: string;
    originSourceDigest: string;
    sourceDigest: string;
    projectionDigest: string;
  };
};
type Input = {
  problem: SolverProblem;
  task: CooperativeTask;
  projectRoot: string;
  dependencies: readonly CooperativeTask[];
  environmentDigest: string;
  env: NodeJS.ProcessEnv;
  signal?: AbortSignal;
  timeoutMs: number;
  installedLibrary?: KnowledgeContextSnapshot;
};

/** Later independent source edits must not reopen an unchanged invalid canonical contract. */
export function taskTypePreflightEnvironmentIdentity(projectRoot: string, env: NodeJS.ProcessEnv): string | undefined {
  const environment = proofReuseEnvironment(projectRoot, env);
  const tools = formalVerificationToolIdentity(projectRoot, environment.env);
  return environment.reusable && tools ? mathDigest(canonicalMathJson([environment.digest, tools])) : undefined;
}

/** The query helper only restores namespace/section/open. Other active scopes need a fuller projection. */
function unsupportedScope(source: string, offset: number): boolean {
  const regions = inspectLeanDeclarationRegions(source),
    clean = maskLeanCommentsAndStrings(source);
  const frames = [false];
  for (const match of clean.slice(0, offset).matchAll(/^.*$/gmu)) {
    if (regions.some(region => match.index! >= region.startOffset && match.index! < region.endOffset)) continue;
    const line = match[0].trim();
    if (/^(?:(?:noncomputable|public|private|meta)\s+)*(?:namespace|section|mutual)\b/u.test(line)) frames.push(false);
    else if (/^end(?:\s|$)/u.test(line) && frames.length > 1) frames.pop();
    else if (
      /^(?:variables?|universes?|include|omit|local|scoped|attribute|set_option)\b/u.test(line) ||
      /^@\[[^\]]*\blocal\b/u.test(line)
    )
      frames[frames.length - 1] = true;
  }
  return frames.some(Boolean);
}

const unknownIdentifier = (message: string) =>
  /^unknown (?:identifier|constant) `([^`\n]+)`/iu.exec(message.trim())?.[1];

/** Imports do not restore aliases for private declarations in the queried file. */
function privateLookupError(
  source: string,
  context: string,
  offset: number,
  namespace: string,
  message: string,
): boolean {
  const unknown = unknownIdentifier(message);
  if (!unknown) return false;
  const prefixes = (name: string) => [
    '',
    ...name
      .split('.')
      .filter(Boolean)
      .map((_, index, parts) => parts.slice(0, index + 1).join('.')),
  ];
  const lookups = new Set(prefixes(namespace)),
    lookupScopes: LeanScope[] = [];
  for (const command of leanScopeCommands(leanDeclarationContextCommands(source, context).before.join('\n'))) {
    if (command[1] !== 'open') {
      updateLeanScopes(lookupScopes, command[1], command[2]?.trim());
      continue;
    }
    const specification = command[2]?.trim().split(/\s+/u) ?? [],
      hiding = specification.indexOf('hiding');
    const names = hiding < 0 ? specification : specification.slice(0, hiding);
    // Hidden members are exclusions, not additional namespaces to open.
    if (hiding >= 0 && specification.slice(hiding + 1).includes(unknown)) continue;
    if (names[0] === 'scoped' || specification.some(name => !/^[\p{L}\p{M}\p{N}_'.?!]+$/u.test(name))) continue;
    for (const name of names)
      for (const prefix of prefixes(leanScopeNamespace(lookupScopes)))
        lookups.add(name.startsWith('_root_.') ? name.slice(7) : [prefix, name].filter(Boolean).join('.'));
  }
  const candidates = new Set(
    unknown.startsWith('_root_.')
      ? [unknown.slice(7)]
      : [...lookups].map(prefix => [prefix, unknown].filter(Boolean).join('.')),
  );
  const clean = maskLeanCommentsAndStrings(source),
    scopes: LeanScope[] = [];
  const regions = inspectLeanDeclarationRegions(source);
  const commands = [...leanScopeCommands(clean)].filter(
    command => !regions.some(region => command.index >= region.startOffset && command.index < region.endOffset),
  );
  let next = 0;
  const declarations =
    /(?<![\p{L}\p{M}\p{N}_'.?!])private\s+(?:(?:noncomputable|protected|nonrec|unsafe|partial|meta)\s+)*(def|abbrev|opaque|theorem|lemma|instance|structure|class|inductive|constant|axiom)\s+([\p{L}\p{M}\p{N}_'][\p{L}\p{M}\p{N}_'?!]*(?:\.[\p{L}\p{M}\p{N}_'][\p{L}\p{M}\p{N}_'?!]*)*)/gu;
  for (const declaration of clean.slice(0, offset).matchAll(declarations)) {
    while (next < commands.length && commands[next]!.index < declaration.index!) {
      const command = commands[next++]!;
      updateLeanScopes(scopes, command[1], command[2]?.trim());
    }
    const name = declaration[2],
      qualified = name.startsWith('_root_.')
        ? name.slice(7)
        : [leanScopeNamespace(scopes), name].filter(Boolean).join('.');
    if (candidates.has(qualified)) return true;
    // Constructors and projections share their private data type's namespace.
    // An imported query cannot establish whether any such member is valid in the original file.
    if (
      ['structure', 'class', 'inductive'].includes(declaration[1]) &&
      [...candidates].some(candidate => candidate.startsWith(qualified + '.'))
    )
      return true;
  }
  return false;
}

function prepare(input: Input) {
  const project = fs.realpathSync(input.projectRoot);
  const taskDigest = taskVersion(input.task),
    environment = proofReuseEnvironment(project, input.env);
  const tools = formalVerificationToolIdentity(project, environment.env);
  assertMathConstructionSources(project, [input.task.proofPath!]);
  const modules = mathLocalModuleBuildOrder(project, input.task.proofPath!);
  const files = [
    ...modules.map(module => module.file),
    ...configs.filter(file => fs.existsSync(path.join(project, file))),
  ];
  const snapshots = files.map(file => {
    const read = readMathFile(path.join(project, file), 4_000_000);
    return { file, source: read.bytes.toString('utf8'), digest: mathDigest(read.bytes), identity: read.identity };
  });
  const sourceDigest = mathDigest(canonicalMathJson(snapshots.map(({ file, digest }) => ({ file, digest }))));
  const source = snapshots.find(file => file.file === input.task.proofPath)!.source;
  const declarations = inspectScopedLeanDeclarations(source);
  const requested = input.task.theoremName!.replace(/^_root_\./u, '');
  const namespace = requested.includes('.') ? requested.slice(0, requested.lastIndexOf('.')) : undefined;
  const exact = declarations.filter(item => item.qualifiedName === requested);
  const originalAnchors = declarations.filter(
    item =>
      item.kind === 'theorem' &&
      (namespace === undefined || item.namespace === namespace) &&
      input.problem.targets.some(
        target => target.proofPath === input.task.proofPath && target.theoremName === item.qualifiedName,
      ),
  );
  // Helper-only modules have no original target. Reuse an established namespace's
  // context only when all its declarations agree on the restorable lookup scope.
  const anchors = exact.length
    ? exact
    : originalAnchors.length
      ? originalAnchors
      : declarations.filter(item => item.namespace === (namespace ?? ''));
  const anchor = anchors[0];
  let reason: string | undefined;
  if (
    !anchor ||
    exact.length > 1 ||
    (!exact.length &&
      new Set(anchors.map(item => canonicalMathJson(leanDeclarationContextCommands(source, item.qualifiedName)))).size >
        1)
  )
    reason = 'declaration-context-unavailable';
  else if (anchors.some(item => unsupportedScope(source, item.startOffset)))
    reason = 'declaration-scope-not-reproducible';
  const available = new Set(
    snapshots
      .filter(file => file.file.endsWith('.lean'))
      .flatMap(file => inspectScopedLeanDeclarations(file.source).map(item => item.qualifiedName)),
  );
  if (input.dependencies.some(task => task.kind === 'lemma' && task.theoremName && !available.has(task.theoremName)))
    reason = 'future-dependency-unavailable';
  const projection =
    !reason && anchor
      ? leanTypeDiagnosticProjection({
          files: snapshots,
          modules,
          file: input.task.proofPath!,
          context: anchor.qualifiedName,
          type: input.task.type!,
        })
      : undefined;
  const binding = {
    project,
    taskDigest,
    context: anchor?.qualifiedName,
    dependencies: input.dependencies.map(task => [task.id, taskVersion(task)]),
    environmentDigest: input.environmentDigest,
    installedLibraryDigest: input.installedLibrary?.digest,
    timeoutMs: Number.isFinite(input.timeoutMs) ? input.timeoutMs : 'unlimited',
    environment: environment.digest ?? mathDigest(canonicalMathJson(environment.env)),
    tools: tools ?? null,
  };
  const key = mathDigest(canonicalMathJson({ ...binding, sourceDigest }));
  const projectionKey =
    projection && mathDigest(canonicalMathJson({ ...binding, projectionDigest: projection.digest }));
  const current = () => {
    try {
      const now = proofReuseEnvironment(project, input.env);
      return (
        !input.signal?.aborted &&
        fs.realpathSync(input.projectRoot) === project &&
        formalVerificationToolIdentity(project, now.env) === tools &&
        canonicalMathJson(now.env) === canonicalMathJson(environment.env) &&
        now.digest === environment.digest &&
        snapshots.every(file => {
          const read = readMathFile(path.join(project, file.file), 4_000_000);
          return read.identity === file.identity && mathDigest(read.bytes) === file.digest;
        }) &&
        canonicalMathJson(mathLocalModuleBuildOrder(project, input.task.proofPath!)) === canonicalMathJson(modules) &&
        canonicalMathJson(configs.filter(file => fs.existsSync(path.join(project, file)))) ===
          canonicalMathJson(files.filter(file => configs.includes(file)))
      );
    } catch {
      return false;
    }
  };
  const missingFrozenImport = (message: string) => {
    const name = unknownIdentifier(message)?.replace(/^_root_\./u, ''),
      library = input.installedLibrary;
    if (!name?.includes('.') || !library) return;
    // The installed index contains public declarations only. A worker can import a pinned module outside the current closure.
    const entry = library.base.entries.find(
      item =>
        item.name === name &&
        !files.includes(item.file) &&
        input.problem.frozenFiles?.[item.file] &&
        input.problem.frozenFiles[item.file] === library.base.contexts[item.contextDigest]?.[item.file],
    );
    return entry?.file.slice(0, -'.lean'.length).replaceAll('/', '.');
  };
  return {
    key,
    projectionKey,
    projection,
    project,
    taskDigest,
    sourceDigest,
    environment,
    tools,
    context: anchor?.qualifiedName,
    reason,
    current,
    missingFrozenImport,
    privateLookupError: (message: string) =>
      Boolean(
        anchor && privateLookupError(source, anchor.qualifiedName, anchor.startOffset, anchor.namespace, message),
      ),
  };
}

/** A normal compiler exit also carries resource, internal and IO errors; those do not invalidate a type. */
function definiteTypeError(message: string): boolean {
  if (
    /\b(?:heartbeats?|deterministic\W+timeout|timeout|timed\s+out|deadline|recursion\s+depth|maxRecDepth|stack\s+overflow|out\s+of\s+memory|memory\s+limit|resource\s+(?:limit|exhausted)|internal\s+(?:error|exception)|uncaught\s+exception|panic|IO(?:[.\s]+error|[.\s]+exception)|system\s+error|permission\s+denied|no\s+space\s+left|input\/output|failed\s+to\s+(?:open|read|write|allocate))\b/iu.test(
      message,
    )
  )
    return false;
  // runParserCategory reports its term-string position inside the query-local
  // Lean diagnostic, for example "<input>:1:361: expected ')', ',' or ':'".
  const diagnostic = message.trim().replace(/^<input>:\d+:\d+:\s*/u, '');
  return (
    /^expected\s+['"`]/iu.test(diagnostic) ||
    /^(?:(?:application\s+)?type mismatch|unknown (?:identifier|constant)|function expected|invalid (?:binder annotation|field(?: notation)?)|unexpected (?:token|identifier|end of input)|expected (?:token|term|type|end of input)|requested type must be closed)\b/iu.test(
      diagnostic,
    )
  );
}

// Checked against Lean v4.34.1: each fails as a bound variable name with "expected '(', '_' or identifier".
const RESERVED_TERM_TOKENS = new Set([
  'λ',
  'Π',
  'Σ',
  'fun',
  'at',
  'by',
  'calc',
  'deriving',
  'do',
  'else',
  'end',
  'exists',
  'forall',
  'from',
  'have',
  'if',
  'in',
  'let',
  'match',
  'open',
  'Prop',
  'show',
  'Sort',
  'suffices',
  'then',
  'Type',
  'where',
  'with',
]);

/**
 * runParserCategory reports only a codepoint position in the type string ("<input>:1:141: expected ..."), never the
 * token it stopped at. Quote that point of the type, and name a reserved token used as an identifier.
 */
export function typeDiagnosticExcerpt(type: string, reason: string): string | undefined {
  const match = /<input>:(\d+):(\d+):/u.exec(reason);
  if (!match) return;
  const line = type.split('\n')[Number(match[1]) - 1],
    column = Number(match[2]);
  if (line === undefined) return;
  const chars = Array.from(line);
  if (column >= chars.length) return;
  const rest = chars.slice(column).join('');
  const token = /^[λΠΣ]/u.test(rest) ? rest[0] : (rest.match(/^[\p{L}_][\p{L}\p{N}_'!?]*/u)?.[0] ?? chars[column]);
  const end = column + Array.from(token).length;
  const excerpt =
    `Type text where the parser stopped (<input>:${match[1]}:${column}, 0-based codepoint column): ` +
    `${column > 60 ? '…' : ''}${chars.slice(Math.max(0, column - 60), column).join('')}⟦${token}⟧` +
    `${chars.slice(end, end + 40).join('')}${end + 40 < chars.length ? '…' : ''}`;
  if (/^\s*[{(]/u.test(type) && /expected\s+['"](?:→|->)/u.test(reason))
    return (
      `${excerpt}\nThe helper type uses declaration-header binders. Supply a closed type term instead: ` +
      '`{s d : ℕ} (a : T) : P` becomes `∀ {s d : ℕ} (a : T), P`. ' +
      'Preserve the binders and conclusion and submit a task revision; the host has not changed this contract.'
    );
  return RESERVED_TERM_TOKENS.has(token)
    ? `${excerpt}\n\`${token}\` is a reserved Lean token, not an identifier; rename that bound variable everywhere in the type.`
    : excerpt;
}

/** Process-local and content-bound; checkpoint JSON never authorizes skipping a new preflight. */
export class TaskTypePreflightCache {
  private readonly results = new Map<
    string,
    { result: TaskTypePreflight; sourceDigest: string; projectionKey?: string }
  >();
  private readonly projections = new Map<string, string>();
  private remember(key: string, value: TaskTypePreflight, sourceDigest: string, projectionKey?: string) {
    const previous = this.results.get(key);
    if (previous?.projectionKey && this.projections.get(previous.projectionKey) === key)
      this.projections.delete(previous.projectionKey);
    this.results.delete(key);
    if (this.results.size >= 64) {
      const oldest = this.results.keys().next().value!,
        evicted = this.results.get(oldest)!;
      if (evicted.projectionKey && this.projections.get(evicted.projectionKey) === oldest)
        this.projections.delete(evicted.projectionKey);
      this.results.delete(oldest);
    }
    this.results.set(key, { result: structuredClone(value), sourceDigest, projectionKey });
    if (projectionKey) this.projections.set(projectionKey, key);
  }
  async check(input: Input): Promise<{ result: TaskTypePreflight; current: () => boolean }> {
    const base = {
      taskDigest: taskVersion(input.task),
      evidence: 'advisory-type-elaboration' as const,
      proofAcceptance: 'not-assessed' as const,
    };
    const dependencies = input.dependencies.map(task => [task.id, taskVersion(task)]);
    const contractError =
      taskTypeContractError(input.task) ?? input.dependencies.map(taskTypeContractError).find(Boolean);
    if (contractError)
      return {
        result: {
          ...base,
          inputDigest: mathDigest(canonicalMathJson([base.taskDigest, dependencies, input.environmentDigest])),
          status: 'invalid',
          reason: contractError,
        },
        current: () =>
          !input.signal?.aborted &&
          taskVersion(input.task) === base.taskDigest &&
          canonicalMathJson(input.dependencies.map(task => [task.id, taskVersion(task)])) ===
            canonicalMathJson(dependencies),
      };
    let snapshot: ReturnType<typeof prepare>;
    try {
      snapshot = prepare(input);
    } catch {
      return {
        result: {
          ...base,
          inputDigest: mathDigest(canonicalMathJson([base.taskDigest, input.environmentDigest])),
          status: 'unavailable',
          reason: 'type-context-or-environment-unavailable',
        },
        current: () => !input.signal?.aborted,
      };
    }
    const result = (status: TaskTypePreflight['status'], reason: string, extra: Partial<TaskTypePreflight> = {}) => ({
      ...base,
      inputDigest: snapshot.key,
      context: snapshot.context,
      status,
      reason,
      ...extra,
    });
    const done = (value: TaskTypePreflight, reused = false) => ({
      result: structuredClone(value),
      current: reused
        ? () => snapshot.current() && artifactCurrent(snapshot.project, value.artifact)
        : snapshot.current,
    });
    if (snapshot.reason) return done(result('deferred', snapshot.reason));
    if (!snapshot.environment.reusable) return done(result('deferred', 'proof-environment-not-frozen'));
    if (!snapshot.tools) return done(result('unavailable', 'actual-lean-tools-unavailable'));
    const cached = snapshot.environment.reusable && this.results.get(snapshot.key);
    if (cached && artifactCurrent(snapshot.project, cached.result.artifact)) return done(cached.result, true);
    const origin = snapshot.projectionKey && this.projections.get(snapshot.projectionKey);
    const projected = origin && this.results.get(origin);
    if (projected && artifactCurrent(snapshot.project, projected.result.artifact)) {
      const reused = result('elaborated', 'closed-type-elaboration-projection-reused', {
        type: projected.result.type,
        artifact: projected.result.artifact,
        projectionReuse: {
          originInputDigest: projected.result.inputDigest,
          originSourceDigest: projected.sourceDigest,
          sourceDigest: snapshot.sourceDigest,
          projectionDigest: snapshot.projection!.digest,
        },
      });
      return done(reused, true);
    }
    try {
      const checked = await checkLeanType({
        projectRoot: snapshot.project,
        file: input.task.proofPath!,
        context: snapshot.context!,
        type: input.task.type!,
        env: snapshot.environment.env,
        signal: input.signal,
        timeoutMs: input.timeoutMs,
      });
      if (
        !snapshot.current() ||
        checked.sourceSnapshotDigest !== snapshot.sourceDigest ||
        checked.projectionDigest !== snapshot.projection!.digest
      )
        return done(result('unavailable', 'type-input-changed-during-check'));
      let value: TaskTypePreflight;
      if (checked.status === 'elaborated')
        value = result('elaborated', 'closed-type-elaborated', { type: checked.type, artifact: checked.artifact });
      else if (
        checked.exitCode === 1 &&
        !checked.timedOut &&
        !('aborted' in checked && checked.aborted) &&
        checked.phases.at(-1)?.file === 'TypeDiagnostic.lean' &&
        checked.firstBlocking?.format === 'lean-json' &&
        checked.firstBlocking.file &&
        path.basename(checked.firstBlocking.file) === 'TypeDiagnostic.lean' &&
        definiteTypeError(checked.firstBlocking.message) &&
        checked.diagnosticArtifacts.length > 0 &&
        checked.diagnosticArtifacts.every(item => item.captureComplete === true)
      ) {
        const missingImport = snapshot.missingFrozenImport(checked.firstBlocking.message);
        const defer = missingImport
          ? `declaration-needs-frozen-import: import ${missingImport}`
          : snapshot.privateLookupError(checked.firstBlocking.message)
            ? 'declaration-private-context-not-reproducible'
            : undefined;
        value = result(
          defer ? 'deferred' : 'invalid',
          (defer ? defer + '\n' : '') + renderLeanDiagnosticMessage(checked.firstBlocking),
          { artifact: checked.artifact },
        );
      } else
        value = result(
          checked.exitCode === 1 && !checked.timedOut ? 'deferred' : 'unavailable',
          checked.firstBlocking ? renderLeanDiagnosticMessage(checked.firstBlocking) : 'type-check-inconclusive',
          { artifact: checked.artifact },
        );
      if (
        snapshot.environment.reusable &&
        ['elaborated', 'invalid'].includes(value.status) &&
        artifactCurrent(snapshot.project, value.artifact)
      ) {
        this.remember(
          snapshot.key,
          value,
          snapshot.sourceDigest,
          value.status === 'elaborated' ? snapshot.projectionKey : undefined,
        );
      }
      return done(value);
    } catch {
      return done(
        result('unavailable', input.signal?.aborted ? 'type-check-aborted' : 'type-check-or-environment-unavailable'),
      );
    }
  }
}
