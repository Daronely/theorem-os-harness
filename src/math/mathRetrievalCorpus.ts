import fs from 'node:fs';
import crypto from 'node:crypto';
import path from 'node:path';
import { z } from 'zod';
import { nativeProcess } from './nativeProcess';
import {
  captureInstalledLeanSources,
  compareCodeUnits as compare,
  INSTALLED_CORPUS_POLICY,
  MAX_INSTALLED_SOURCE_FILE_BYTES,
  isAllowedInstalledLeanSource,
} from './installedPackageSearch';
import { canonicalMathJson, mathDigest, mathFileIdentity, readMathText } from './mathRuntimeIo';
import { assertMathCanonicalPath } from './paths';
import { inspectLeanDeclarations } from './leanSource';
import { mathlibTheoremAliases } from './mathlibTheoremAliases';
import { mathlibAdditiveTheorems, type MathlibAdditiveTheorem } from './mathlibAdditiveIndex';
import { goalPremiseKeys, matchedGoalPremises } from './leanGoalPremises';
import { goalSpecialization } from './leanGoalSpecialization';
import { mathConceptSurfaces, mathSearchConcepts } from './mathSearchConcepts';
import {
  isSimpleLeanName,
  leanLookupReference,
  maskLeanCommentsAndStrings,
  leanScopeCommands,
  leanScopeNamespace,
  updateLeanScopes,
  leanSurfaceTokens,
  leanTopLevelTokenIndexes,
  leanConclusionTokens,
  reversedLeanComparisons,
  type LeanScope,
} from './leanSyntax';
const MAX_FILE_BYTES = MAX_INSTALLED_SOURCE_FILE_BYTES;
const digestSchema = z.string().regex(/^[0-9a-f]{64}$/u);
const relativeFileSchema = z
  .string()
  .min(1)
  .max(1024)
  .refine(
    value =>
      !value.includes('\\') &&
      !path.posix.isAbsolute(value) &&
      value.split('/').every(part => part !== '' && part !== '.' && part !== '..'),
  );
const identitySchema = z
  .object({
    path: relativeFileSchema,
    sha256: digestSchema,
    bytes: z.number().int().nonnegative().max(MAX_FILE_BYTES),
  })
  .strict();
const corpusSchema = z
  .object({
    schema: z.literal('deepscientist.math.retrieval-corpus.v1'),
    algorithm: z.literal('installed-lexical-v1-codepoint'),
    originSha256: digestSchema.optional(),
    projectSubdirectory: relativeFileSchema.optional(),
    packageSourceRoot: z
      .string()
      .refine(value => path.isAbsolute(value))
      .optional(),
    implementation: z
      .object({
        sha256: digestSchema,
        bytes: z
          .number()
          .int()
          .positive()
          .max(256 * 1024 * 1024),
      })
      .strict()
      .optional(),
    policy: z
      .unknown()
      .refine(
        value => canonicalMathJson(value) === canonicalMathJson(INSTALLED_CORPUS_POLICY),
        'math_corpus_policy_changed',
      ),
    scopes: z.array(z.string().min(1).max(128)).min(1).max(2),
    environment: z
      .array(z.object({ path: relativeFileSchema, identity: identitySchema.nullable() }).strict())
      .min(2)
      .max(9),
    sources: z
      .array(
        z
          .object({
            identity: identitySchema,
            packageName: z.string().min(1).max(256),
            packageRevision: z.string().max(256).optional(),
            sourceModule: z.string().min(1).max(1024),
          })
          .strict(),
      )
      .min(1),
  })
  .strict();

export type MathRetrievalCorpus = z.infer<typeof corpusSchema>;

const sourceCache = new Map<string, { identity: string; bytes: Buffer; sha256: string }>();
let sourceCacheBytes = 0;
const MAX_SOURCE_CACHE_BYTES = 64 * 1024 * 1024;

function readSource(root: string, relative: string) {
  relativeFileSchema.parse(relative);
  const file = path.join(fs.realpathSync(root), relative);
  if (fs.realpathSync(file) !== file) throw new Error('math_corpus_symlink');
  const fd = fs.openSync(file, fs.constants.O_RDONLY | fs.constants.O_NOFOLLOW | fs.constants.O_NONBLOCK);
  try {
    const before = fs.fstatSync(fd, { bigint: true });
    if (!before.isFile() || before.size > BigInt(MAX_FILE_BYTES)) throw new Error('math_corpus_invalid_file');
    const stamp = mathFileIdentity(before),
      previous = sourceCache.get(file);
    if (previous?.identity === stamp && mathFileIdentity(fs.lstatSync(file, { bigint: true })) === stamp) {
      return previous;
    }
    const buffer = Buffer.alloc(Number(before.size) + 1);
    let length = 0;
    while (length < buffer.length) {
      const count = fs.readSync(fd, buffer, length, buffer.length - length, length);
      if (count === 0) break;
      length += count;
    }
    if (length > MAX_FILE_BYTES) throw new Error('math_corpus_invalid_file');
    const bytes = buffer.subarray(0, length);
    const after = fs.fstatSync(fd, { bigint: true });
    const current = fs.lstatSync(file, { bigint: true });
    if (stamp !== mathFileIdentity(after) || stamp !== mathFileIdentity(current) || fs.realpathSync(file) !== file) {
      throw new Error('math_corpus_file_changed');
    }
    if (previous) {
      sourceCacheBytes -= previous.bytes.length;
      sourceCache.delete(file);
    }
    const source = { identity: stamp, bytes, sha256: mathDigest(bytes) };
    // Sequential scans larger than the budget must not evict every cached file on each pass.
    if (sourceCacheBytes + bytes.length <= MAX_SOURCE_CACHE_BYTES && sourceCache.size < 32768) {
      sourceCache.set(file, source);
      sourceCacheBytes += bytes.length;
    }
    return source;
  } finally {
    fs.closeSync(fd);
  }
}

const identity = (relative: string, bytes: Buffer, sha256 = mathDigest(bytes)) => ({
  path: relative,
  bytes: bytes.length,
  sha256,
});

function environmentIdentity(root: string, relative: string) {
  try {
    const source = readSource(root, relative);
    return identity(relative, source.bytes, source.sha256);
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === 'ENOENT') return null;
    throw error;
  }
}

// Keep TextDecoder's public error type when verification crosses the addon boundary.
function retrievalError(error: unknown): never {
  if (error instanceof Error && error.message === 'The encoded data was not valid for encoding utf-8')
    throw new TypeError(error.message);
  throw error;
}

const packagePrefix = '.lake/packages/';

function sourceLocation(projectRoot: string, corpus: Pick<MathRetrievalCorpus, 'packageSourceRoot'>, relative: string) {
  if (!relative.startsWith(packagePrefix)) return { root: projectRoot, relative };
  const lakeRoot = path.join(projectRoot, '.lake');
  if (!corpus.packageSourceRoot && fs.realpathSync(lakeRoot) !== lakeRoot) throw new Error('math_corpus_symlink');
  // Only the packages entry may point to a shared cache; reads below reject links inside it.
  const packageRoot = corpus.packageSourceRoot || fs.realpathSync(path.join(lakeRoot, 'packages'));
  if (fs.realpathSync(packageRoot) !== packageRoot) throw new Error('math_corpus_package_root_changed');
  return { root: packageRoot, relative: relative.slice(packagePrefix.length) };
}

export async function createMathRetrievalCorpus(root: string, scopes: readonly string[]): Promise<MathRetrievalCorpus> {
  if (nativeProcess)
    return corpusSchema.parse(await nativeProcess.captureRetrievalCorpus(root, scopes).catch(retrievalError));
  const sources = await captureInstalledLeanSources(root, scopes);
  const environmentPaths = new Set(['lean-toolchain', 'lake-manifest.json', 'lakefile.toml', 'lakefile.lean']);
  for (const source of sources) {
    const packageRoot = source.packageRoot!;
    environmentPaths.add(`${packageRoot}/lakefile.toml`);
    environmentPaths.add(`${packageRoot}/lakefile.lean`);
  }
  const corpus = corpusSchema.parse({
    schema: 'deepscientist.math.retrieval-corpus.v1',
    algorithm: 'installed-lexical-v1-codepoint',
    policy: INSTALLED_CORPUS_POLICY,
    scopes: [...scopes],
    environment: [...environmentPaths].toSorted(compare).map(file => {
      const location = sourceLocation(fs.realpathSync(root), {}, file);
      const actual = environmentIdentity(location.root, location.relative);
      return { path: file, identity: actual ? { ...actual, path: file } : null };
    }),
    sources: sources
      .map(source => ({
        identity: identity(source.sourceFile, Buffer.from(source.source, 'utf8')),
        packageName: source.packageName,
        packageRevision: source.packageRevision,
        sourceModule: source.sourceModule,
      }))
      .toSorted((a, b) => compare(a.identity.path, b.identity.path)),
  });
  // Re-capture at publication to detect changes in package metadata or file selection during creation.
  const recaptured = await captureInstalledLeanSources(root, scopes);
  if (
    recaptured.length !== sources.length ||
    recaptured.some((source, index) => {
      const original = sources[index]!;
      return (
        source.packageName !== original.packageName ||
        source.packageRevision !== original.packageRevision ||
        source.packageRoot !== original.packageRoot ||
        source.sourceModule !== original.sourceModule ||
        source.sourceFile !== original.sourceFile ||
        source.source !== original.source
      );
    })
  ) {
    throw new Error('math_corpus_capture_changed');
  }
  // Re-capture already checked every source's path and stable bytes. Validate that
  // snapshot and current environment without a third full source read.
  verifyMathRetrievalCorpusWithVisitor(
    root,
    corpus,
    undefined,
    new Map(recaptured.map(source => [source.sourceFile, source.source])),
  );
  return corpus;
}

type VerifiedMathRetrievalSource = Readonly<{
  sourceFile: string;
  sourceModule: string;
  packageName: string;
  packageRevision?: string;
  source: string;
  sha256: string;
}>;

/** Verify every frozen source; an optional visitor avoids retaining the full corpus in memory. */
function verifyMathRetrievalCorpusWithVisitor(
  root: string,
  value: unknown,
  visit?: (source: VerifiedMathRetrievalSource) => void,
  capturedSources?: ReadonlyMap<string, string>,
) {
  const corpus = corpusSchema.parse(value);
  if (nativeProcess && !visit && !capturedSources) {
    try {
      nativeProcess.verifyRetrievalCorpus(root, JSON.stringify(corpus));
    } catch (error) {
      retrievalError(error);
    }
    return corpus;
  }
  const projectRoot = path.join(fs.realpathSync(root), corpus.projectSubdirectory ?? '');
  if (fs.realpathSync(projectRoot) !== projectRoot) throw new Error('math_corpus_project_path_invalid');
  if (
    new Set(corpus.sources.map(s => s.identity.path)).size !== corpus.sources.length ||
    new Set(corpus.scopes).size !== corpus.scopes.length ||
    new Set(corpus.environment.map(f => f.path)).size !== corpus.environment.length
  ) {
    throw new Error('math_corpus_duplicate_entry');
  }
  for (const required of ['lean-toolchain', 'lake-manifest.json']) {
    if (!corpus.environment.find(entry => entry.path === required)?.identity)
      throw new Error('math_corpus_environment_missing');
  }
  if (
    corpus.packageSourceRoot &&
    !corpus.environment.find(entry => entry.path === '.lake/package-overrides.json')?.identity
  )
    throw new Error('math_corpus_environment_missing');
  for (const entry of corpus.environment) {
    const location = sourceLocation(projectRoot, corpus, entry.path);
    const actual = environmentIdentity(location.root, location.relative);
    if (canonicalMathJson(actual ? { ...actual, path: entry.path } : null) !== canonicalMathJson(entry.identity)) {
      throw new Error('math_corpus_environment_changed');
    }
  }
  const decoder = new TextDecoder('utf-8', { fatal: true });
  for (const entry of corpus.sources) {
    if (!entry.identity.path.startsWith('.lake/packages/')) throw new Error('math_corpus_source_outside_packages');
    if (!isAllowedInstalledLeanSource(entry.identity.path.slice('.lake/packages/'.length)))
      throw new Error('math_corpus_source_excluded');
    const location = sourceLocation(projectRoot, corpus, entry.identity.path);
    const captured = capturedSources?.get(entry.identity.path);
    const bytesFromCapture = captured === undefined ? undefined : Buffer.from(captured, 'utf8');
    const { bytes, sha256 } = bytesFromCapture
      ? { bytes: bytesFromCapture, sha256: mathDigest(bytesFromCapture) }
      : readSource(location.root, location.relative);
    if (bytes.length !== entry.identity.bytes || sha256 !== entry.identity.sha256)
      throw new Error('math_corpus_source_changed');
    const source = captured ?? decoder.decode(bytes);
    visit?.({
      sourceFile: corpus.packageSourceRoot
        ? path.join(location.root, location.relative)
        : corpus.projectSubdirectory
          ? `${corpus.projectSubdirectory}/${entry.identity.path}`
          : entry.identity.path,
      sourceModule: entry.sourceModule,
      packageName: entry.packageName,
      packageRevision: entry.packageRevision,
      source,
      sha256,
    });
  }
  return corpus;
}

export function assertMathRetrievalCorpus(root: string, value: unknown): void {
  verifyMathRetrievalCorpusWithVisitor(root, value);
}

/** Track ordinary source scopes; names remain lookup hints until checked in Lean. */
function searchableDeclarations(source: string) {
  const docs: { start: number; end: number }[] = [];
  const clean = maskLeanCommentsAndStrings(source, (start, end) => docs.push({ start, end }));
  // `deriving instance C for T` generates an instance; C is not its name.
  // Hide only that keyword from the shared declaration lexer, preserving all
  // offsets and leaving the following named declaration available for parsing.
  let declarationSource = source;
  for (const match of clean.matchAll(/\bderiving\s+instance\b/gu)) {
    const offset = match.index! + match[0].lastIndexOf('instance');
    declarationSource =
      declarationSource.slice(0, offset) +
      ' '.repeat('instance'.length) +
      declarationSource.slice(offset + 'instance'.length);
  }
  const commands = leanScopeCommands(clean);
  const scopes: LeanScope[] = [];
  const namespacesWithAbs = new Set<string>();
  const context: string[][] = [[]];
  let command = commands.next();
  let sourceLine = 1;
  let newline = source.indexOf('\n');
  let nextDoc = 0;
  return inspectLeanDeclarations(declarationSource).map(declaration => {
    while (!command.done && command.value.index < declaration.startOffset) {
      const [, kind, rest] = command.value;
      const name = rest?.trim();
      if (kind === 'namespace' || kind === 'section' || kind === 'mutual') {
        updateLeanScopes(scopes, kind, name);
        context.push([]);
      } else if (kind === 'end') {
        updateLeanScopes(scopes, kind, name);
        if (context.length > 1) context.pop();
      } else if (kind === 'variable' || (kind === 'open' && name && !/\bin\s*$/u.test(name))) {
        let text = command.value[0].trim();
        let end = command.value.index + command.value[0].length;
        const balance = (s: string) =>
          [...s].reduce((n, c) => n + ('([{⦃'.includes(c) ? 1 : ')]}⦄'.includes(c) ? -1 : 0), 0);
        const indent = command.value[0].match(/^[ \t]*/u)![0].length;
        let depth = kind === 'variable' ? balance(text) : 0;
        while (kind === 'variable' && end < declaration.startOffset && !/\bin\s*$/u.test(text)) {
          const next = clean.indexOf('\n', end + 1);
          const finish = Math.min(next < 0 ? clean.length : next, declaration.startOffset);
          const line = clean.slice(end + 1, finish);
          end = finish;
          if (!line.trim()) continue;
          const binder = line.match(/^([ \t]+)[([{⦃]/u);
          if (depth <= 0 && !(binder && binder[1].length > indent)) break;
          text += '\n' + line;
          depth += balance(line);
        }
        const sectionContext = context.at(-1)!;
        sectionContext.push(text.trim());
      }
      command = commands.next();
    }
    while (newline >= 0 && newline < declaration.startOffset) {
      sourceLine++;
      newline = source.indexOf('\n', newline + 1);
    }
    const namespace = leanScopeNamespace(scopes);
    const qualifiedName = declaration.name.startsWith('_root_.')
      ? declaration.name.slice('_root_.'.length)
      : [namespace, declaration.name].filter(Boolean).join('.');
    const sourceContext = context.flat().join('\n');
    // Use the lexical namespace even for a theorem whose own name starts with _root_.
    if (qualifiedName.endsWith('.abs')) namespacesWithAbs.add(qualifiedName.slice(0, -4));
    const shadowedAbs =
      namespacesWithAbs.size > 0 &&
      declaration.declarationType.includes('abs') &&
      [...namespacesWithAbs].some(
        ns =>
          ns === namespace ||
          namespace.startsWith(ns + '.') ||
          sourceContext.split('\n').some(line => line.startsWith('open ') && line.slice(5).split(/\s+/u).includes(ns)),
      );
    let doc: (typeof docs)[number] | undefined;
    while (docs[nextDoc]?.end <= declaration.startOffset) doc = docs[nextDoc++];
    // A declaration can have attributes or modifiers between its doc comment and keyword.
    // Ignore comments preceding another command or embedded in a proof or a string.
    const docComment =
      doc &&
      /^\s*(?:@\[[^\]]*\]\s*|(?:private|protected|public|noncomputable|nonrec|partial|unsafe|local|scoped|meta)\s+)*$/u.test(
        clean.slice(doc.end, declaration.startOffset),
      )
        ? source.slice(doc.start + 3, Math.min(doc.end - 2, doc.start + 3000))
        : undefined;
    return {
      ...declaration,
      ...(shadowedAbs ? { shadowedAbs: true } : {}),
      qualifiedName,
      sourceLine,
      sourceContext: sourceContext.slice(0, 2000),
      contextTruncated: sourceContext.length > 2000,
      docComment,
    };
  });
}

export type MathRetrievalCache = Readonly<{ directory: string; implementation: string; secret: string }>;

/** Cache parsed hints only; current frozen source verification always runs first. */
function indexedDeclarations(source: VerifiedMathRetrievalSource, cache?: MathRetrievalCache) {
  if (!cache) return searchableDeclarations(source.source);
  const key = mathDigest(`math-retrieval-index.v4\0${cache.implementation}\0${source.sha256}`);
  const file = path.join(cache.directory, `${key}.json`);
  const signature = (payload: string) =>
    crypto.createHmac('sha256', cache.secret).update(key).update('\0').update(payload).digest('hex');
  try {
    assertMathCanonicalPath(cache.directory);
    const saved = JSON.parse(readMathText(file, 32 * 1024 * 1024));
    if (typeof saved.payload === 'string' && saved.signature === signature(saved.payload))
      return JSON.parse(saved.payload) as ReturnType<typeof searchableDeclarations>;
  } catch {
    /* Missing or changed caches are rebuilt from verified source. */
  }
  const declarations = searchableDeclarations(source.source);
  const temporary = path.join(cache.directory, `${key}.${crypto.randomUUID()}.tmp`);
  try {
    fs.mkdirSync(cache.directory, { recursive: true, mode: 0o700 });
    assertMathCanonicalPath(cache.directory);
    const payload = JSON.stringify(declarations);
    const contents = JSON.stringify({ payload, signature: signature(payload) });
    if (Buffer.byteLength(contents) <= 32 * 1024 * 1024) {
      fs.writeFileSync(temporary, contents, { flag: 'wx', mode: 0o600 });
      fs.renameSync(temporary, file);
    }
  } catch {
    /* Cache availability cannot change lookup results. */
  } finally {
    try {
      fs.rmSync(temporary, { force: true });
    } catch {}
  }
  return declarations;
}

function* searchDeclarations(
  source: VerifiedMathRetrievalSource,
  cache: MathRetrievalCache | undefined,
  generated: readonly MathlibAdditiveTheorem[] | undefined,
) {
  const declarations = indexedDeclarations(source, cache);
  for (const declaration of declarations) yield { declaration, translation: undefined };
  if (generated?.length) {
    const originals = new Map(declarations.map(declaration => [declaration.qualifiedName, declaration]));
    for (const translation of generated) {
      const declaration = originals.get(translation.from);
      if (declaration?.kind === 'theorem' && !originals.has(translation.name)) yield { declaration, translation };
    }
  }
}

/** Lean's set intersection binds tighter than union. Ignore optional grouping of simple operands. */
function normalizeSetUnionPattern(tokens: string[]) {
  if (!tokens.includes('∪') || !tokens.includes('∩')) return tokens;
  const remove = new Set<number>();
  for (let index = 0; index + 4 < tokens.length; index++) {
    const [open, left, op, right, close] = tokens.slice(index, index + 5);
    if (open !== '(' || op !== '∩' || close !== ')' || !/^\$\d+$/u.test(left) || !/^\$\d+$/u.test(right)) continue;
    const before = tokens[index - 1],
      after = tokens[index + 5];
    if (
      (before === '∪' || after === '∪') &&
      (before === undefined || ['(', '∪', '=', '⊆'].includes(before)) &&
      (after === undefined || [')', '∪', '=', '⊆'].includes(after))
    ) {
      remove.add(index);
      remove.add(index + 4);
    }
  }
  return tokens.filter((_, index) => !remove.has(index));
}

/** Recognize the common untyped binders in ∫ x, …, ∑ x, … and ∑ x ∈ s, … (also ∏). */
function goalNotationBinders(tokens: readonly string[]) {
  const binders = new Map<number, { name: string; bodyStart: number; local: string }>();
  const memberships = new Set<number>();
  for (let index = 0; index + 2 < tokens.length; index++) {
    const operator = tokens[index];
    if (operator !== '∫' && operator !== '∑' && operator !== '∏') continue;
    const name = tokens[index + 1];
    if (!isSimpleLeanName(name) || name.includes('.')) continue;
    let comma = index + 2;
    if (operator !== '∫' && tokens[comma] === '∈') {
      const membership = comma++;
      let depth = 0;
      // The set expression may be an application or contain parentheses.
      for (; comma < tokens.length; comma++) {
        const token = tokens[comma];
        if (depth === 0 && [',', '∫', '∑', '∏', '=', '≤', '≥', '↔'].includes(token)) break;
        if ('([{⟨⦃'.includes(token)) depth++;
        if (')]}⟩⦄'.includes(token)) {
          depth--;
          if (depth < 0) break;
        }
      }
      if (tokens[comma] === ',') memberships.add(membership);
    }
    if (tokens[comma] === ',') binders.set(index + 1, { name, bodyStart: comma + 1, local: `$i${binders.size}` });
  }
  return { binders, memberships };
}

const setImageOperators = new Map([
  ['Set.image', "''"],
  ['Set.preimage', "⁻¹'"],
]);
const applicationBoundaries = new Set([
  '=',
  '≠',
  '⊆',
  '⊇',
  '⊂',
  '⊃',
  '∈',
  '∉',
  '∪',
  '∩',
  '\\',
  '↔',
  '<->',
  '∧',
  '∨',
  ',',
]);

// Exclusive end of one parenthesized argument; return start if it is unclosed.
function parenthesizedEnd(tokens: string[], start: number) {
  let depth = 0;
  for (let i = start; i < tokens.length; i++) {
    if (tokens[i] === '(') depth++;
    else if (tokens[i] === ')' && --depth === 0) return i + 1;
  }
  return start;
}

const absoluteValueToken = '|·|';
const scalarOperators = new Set(['+', '-', '*', '/', '^']);

/** Outer parentheses around a complete term operand do not change a comparison. */
function normalizeComparisonOperands(tokens: string[]) {
  if (tokens[0] !== '(' && tokens.at(-1) !== ')') return tokens;
  const comparisons = leanTopLevelTokenIndexes(tokens).filter(i =>
    ['=', '≠', '<', '>', '<=', '>=', '≤', '≥', '⊆', '⊇', '⊂', '⊃', '∈', '∉', '∣'].includes(tokens[i]),
  );
  if (comparisons.length !== 1) return tokens;
  const unwrap = (side: string[]) => {
    let start = 0,
      end = side.length;
    while (side[start] === '(' && side[end - 1] === ')' && parenthesizedEnd(side, start) === end) {
      start++;
      end--;
    }
    if (!start) return side;
    const term = side.slice(start, end);
    // Tuples, type ascriptions and binders can require these parentheses.
    const simple =
      term.length &&
      leanTopLevelTokenIndexes(term).every(i => {
        const t = term[i];
        return isSimpleLeanName(t)
          ? !['fun', 'let', 'if', 'match', 'by', 'do', 'show', 'forall', 'exists', 'λ'].includes(t)
          : /^\d+$/u.test(t) ||
              scalarOperators.has(t) ||
              ['(', ')', '∩', '∪', '\\', 'ᶜ', '‖', '|', '√', '•'].includes(t);
      });
    return simple ? term : side;
  };
  const index = comparisons[0];
  return [...unwrap(tokens.slice(0, index)), tokens[index], ...unwrap(tokens.slice(index + 1))];
}

const scalarBoundary = (token: string) =>
  scalarOperators.has(token) || applicationBoundaries.has(token) || ['<', '>', '≤', '≥', '<=', '>='].includes(token);

/** Align ordinary scalar expressions in bars and in a unary application of abs. */
function normalizeAbsoluteValues(tokens: string[], named: boolean) {
  if (!tokens.includes('|') && !tokens.includes('_root_.abs') && !(named && tokens.includes('abs'))) return tokens;
  // These constructs introduce local names or use bars to separate patterns.
  if (tokens.some(t => ['match', 'fun', 'λ', 'let', '∑', '∏', '∫', '{'].includes(t))) return tokens;
  const result: string[] = [];
  for (let i = 0; i < tokens.length; i++) {
    const t = tokens[i];
    if (
      (t === '|' || t === '_root_.abs' || (named && t === 'abs')) &&
      (i === 0 || tokens[i - 1] === '(' || scalarBoundary(tokens[i - 1]))
    ) {
      const start = i + 1;
      let end = start;
      if (t === '|') {
        // Stay inside this operand; never pair bars across a relation or unmatched parenthesis.
        let depth = 0;
        for (; end < tokens.length; end++) {
          const part = tokens[end];
          if (part === '(') depth++;
          else if (part === ')' && depth > 0) depth--;
          else if (!isSimpleLeanName(part) && !/^\d+$/u.test(part) && !scalarOperators.has(part)) break;
        }
        if (depth || tokens[end] !== '|' || end === start) end = start;
      } else if (tokens[start] === '(') end = parenthesizedEnd(tokens, start);
      else if (isSimpleLeanName(tokens[start]) || /^\d+$/u.test(tokens[start] ?? '')) end++;
      const next = t === '|' ? end + 1 : end;
      if (end > start && (next === tokens.length || tokens[next] === ')' || scalarBoundary(tokens[next]))) {
        const wrapped = tokens[start] === '(' && parenthesizedEnd(tokens, start) === end;
        const operand = wrapped ? tokens.slice(start + 1, end - 1) : tokens.slice(start, end);
        result.push(absoluteValueToken, '(', ...operand, ')');
        i = next - 1;
        continue;
      }
    }
    result.push(t);
  }
  return result;
}

/** Recognize fully applied Set.image / Set.preimage with an atomic function argument. */
function normalizeSetImageApplications(tokens: string[]) {
  if (!tokens.some(token => setImageOperators.has(token))) return tokens;
  const result = [...tokens];
  for (let i = 0; i + 2 < tokens.length; i++) {
    const operator = setImageOperators.get(tokens[i]);
    if (
      !operator ||
      !isSimpleLeanName(tokens[i + 1]) ||
      (i > 0 && tokens[i - 1] !== '(' && !applicationBoundaries.has(tokens[i - 1]))
    )
      continue;
    let end = i + 2;
    if (tokens[end] === '(') {
      end = parenthesizedEnd(tokens, end);
      if (end === i + 2) continue;
    } else if (isSimpleLeanName(tokens[end]) || tokens[end] === '∅') end++;
    else continue;
    // Keep partial applications, extra arguments and postfix operators in their original grouping.
    if (end < tokens.length && tokens[end] !== ')' && !applicationBoundaries.has(tokens[end])) continue;
    result[i] = tokens[i + 1];
    result[i + 1] = operator;
  }
  return result;
}

/** Expand an applied composition of named functions, without changing the grouping of a surrounding application. */
function normalizeAppliedComposition(tokens: string[]) {
  if (!tokens.includes('∘')) return tokens;
  const result: string[] = [];
  for (let i = 0; i < tokens.length; i++) {
    if (
      tokens[i] === '(' &&
      tokens[i + 2] === '∘' &&
      tokens[i + 4] === ')' &&
      isSimpleLeanName(tokens[i + 1]) &&
      isSimpleLeanName(tokens[i + 3]) &&
      (i === 0 || tokens[i - 1] === '(' || applicationBoundaries.has(tokens[i - 1]))
    ) {
      const start = i + 5;
      let end = start;
      if (tokens[start] === '(') end = parenthesizedEnd(tokens, start);
      else if (isSimpleLeanName(tokens[start]) || /^\d+$/u.test(tokens[start] ?? '')) end++;
      if (end > start && (end === tokens.length || tokens[end] === ')' || applicationBoundaries.has(tokens[end]))) {
        result.push(tokens[i + 1], '(', tokens[i + 3], ...tokens.slice(start, end), ')');
        i = end - 1;
        continue;
      }
    }
    result.push(tokens[i]);
  }
  return result;
}

/** Surface syntax ranks lookup hints; Lean still decides whether a premise applies. */
function goalRanker(goal: string) {
  const relations: Record<string, string> = {
    '=': 'Eq',
    '≠': 'Ne',
    '<': 'LT.lt',
    '>': 'GT.gt',
    '≤': 'LE.le',
    '≥': 'GE.ge',
    '<=': 'LE.le',
    '>=': 'GE.ge',
    '∈': 'Membership.mem',
    '⊆': 'Subset',
    '⊇': 'Superset',
    '⊂': 'SSubset',
    '⊃': 'SSuperset',
    '∣': 'Dvd.dvd',
    '∧': 'And',
    '∨': 'Or',
    '↔': 'Iff',
    '<->': 'Iff',
    '¬': 'Not',
  };
  const aliases: Record<string, string> = { ℕ: 'Nat', ℤ: 'Int', ℚ: 'Rat', ℝ: 'Real', ℂ: 'Complex' };
  const notation = new Map([
    ['√', 'sqrt'],
    ['#', 'card'],
  ]);
  const sourceNotation = new Map([
    ['sqrt', /√/u],
    ['card', /#[\p{L}_(]/u],
  ]);
  const wideScope = new Set(['→', '->', '∃', 'exists', '∀', 'forall', 'if', 'match', 'fun', 'let', 'show', 'by', 'do']);
  const identifiers = /[\p{L}_][\p{L}\p{M}\p{N}_'.]*/gu;
  type LocalType = { kind: 'parameter' | 'compound' } | { kind: 'named'; name: string };
  const shape = (source: string, context = '', { declaration = false, reverse = false, shadowedAbs = false } = {}) => {
    const clean = maskLeanCommentsAndStrings(source);
    const scope = context ? `${context.replace(/^open\s.*$/gmu, '')}\n${clean}` : clean;
    const bound = new Set<string>();
    const localTypes = new Map<string, { head: string; bare: boolean }>();
    for (const match of scope.matchAll(
      /(?:^|[\n({⦃∀∃])\s*([\p{L}\p{M}\p{N}_'\s]+?)\s*:\s*([\p{L}_][\p{L}\p{M}\p{N}_'.]*)?/gu,
    )) {
      const head = match[2];
      const type = head && {
        head,
        bare: /^[ \t]*(?:[)\]}⦄,\r\n]|$)/u.test(scope.slice(match.index + match[0].length)),
      };
      for (const name of match[1].match(identifiers) ?? []) {
        bound.add(name);
        if (type) localTypes.set(name, type);
      }
    }
    for (const match of scope.matchAll(/(?:[∀∃]|\bforall)\s+([\p{L}\p{M}\p{N}_'\s]+?)\s*,/gu))
      for (const name of match[1].match(identifiers) ?? []) bound.add(name);
    const marker = Math.max(clean.lastIndexOf('⊢'), clean.lastIndexOf('|-'));
    const target = marker < 0 ? clean : clean.slice(marker + (clean[marker] === '⊢' ? 1 : 2));
    let tokens = leanSurfaceTokens(target);
    if (declaration) {
      const colon = leanTopLevelTokenIndexes(tokens).find(index => tokens[index] === ':');
      // Lean infers binder types in headers such as `(x) {y : ℝ}`.
      if (colon !== undefined) {
        const prefix = tokens.slice(0, colon);
        const top = leanTopLevelTokenIndexes(prefix);
        for (let i = 0; i + 1 < top.length; i++) {
          const [start, end] = [top[i], top[i + 1]];
          if (prefix[start] !== '(' || prefix[end] !== ')') continue;
          const names = prefix.slice(start + 1, end);
          if (names.every(name => isSimpleLeanName(name) && !name.includes('.'))) {
            for (const name of names) bound.add(name);
          }
        }
      }
      tokens = colon === undefined ? [] : tokens.slice(colon + 1);
    }
    tokens = normalizeAppliedComposition(normalizeComparisonOperands(leanConclusionTokens(tokens).tokens));
    if (!bound.has('Set')) tokens = normalizeSetImageApplications(tokens);
    tokens = normalizeAbsoluteValues(tokens, !bound.has('abs') && !shadowedAbs);
    let { binders, memberships } = goalNotationBinders(tokens);
    let outerIndexes = leanTopLevelTokenIndexes(tokens).filter(index => !memberships.has(index));
    const relationIndexes = outerIndexes.filter(index => Object.hasOwn(relations, tokens[index]));
    const equivalences = relationIndexes.filter(index => relations[tokens[index]] === 'Iff');
    const symmetryIndex =
      equivalences.length === 1
        ? equivalences[0]
        : relationIndexes.length === 1 && tokens[relationIndexes[0]] === '='
          ? relationIndexes[0]
          : undefined;
    const canReverse = symmetryIndex !== undefined && symmetryIndex > 0 && symmetryIndex < tokens.length - 1;
    const simpleOperands = canReverse && !outerIndexes.some(index => wideScope.has(tokens[index]));
    if (reverse && simpleOperands) {
      tokens = [...tokens.slice(symmetryIndex + 1), tokens[symmetryIndex], ...tokens.slice(0, symmetryIndex)];
      ({ binders, memberships } = goalNotationBinders(tokens));
      outerIndexes = leanTopLevelTokenIndexes(tokens).filter(index => !memberships.has(index));
    }
    // Canonicalize a single outer comparison before assigning local-variable IDs.
    // Leave comparisons within compound propositions to the surface matcher.
    if (relationIndexes.length === 1 && !['∃', 'exists'].includes(tokens[0])) {
      const index = relationIndexes[0];
      const operator = tokens[index];
      if (index > 0 && index < tokens.length - 1) {
        if (operator === '<=') {
          tokens[index] = '≤';
        } else if (reversedLeanComparisons.has(operator)) {
          tokens = [...tokens.slice(index + 1), reversedLeanComparisons.get(operator)!, ...tokens.slice(0, index)];
          ({ binders, memberships } = goalNotationBinders(tokens));
          outerIndexes = leanTopLevelTokenIndexes(tokens).filter(index => !memberships.has(index));
        }
      }
    }
    const outer = outerIndexes.map(index => tokens[index]);
    const strongest = ['↔', '<->', '∨', '∧', '¬'].find(token => outer.includes(token));
    const head =
      tokens[0] === '∃' || tokens[0] === 'exists'
        ? 'Exists'
        : strongest
          ? relations[strongest]
          : (outer.map(token => relations[token]).find(Boolean) ??
            outer.find(token => /^[\p{L}_]/u.test(token) && !bound.has(token)));
    const terms = new Set(
      (scope.match(identifiers) ?? [])
        .filter(
          token =>
            !bound.has(token) && !['variable', 'open', 'scoped', 'Type', 'Prop', 'Sort', 'forall'].includes(token),
        )
        .flatMap(token => (aliases[token] ?? token).split('.').filter(part => !bound.has(part))),
    );
    // Keep operators and constants from the conclusion. Locals and generic
    // proposition heads would otherwise make this an almost unconstrained scan.
    const locals = new Map<string, string>();
    const activeBinders: { name: string; depth: number; local: string }[] = [];
    const startingBinders = new Map<number, { name: string; local: string }>();
    for (const binding of binders.values()) startingBinders.set(binding.bodyStart, binding);
    let depth = 0;
    const pattern = tokens.flatMap((token, index) => {
      const starting = startingBinders.get(index);
      if (starting) activeBinders.push({ ...starting, depth });
      if ('([{⟨⦃'.includes(token)) depth++;
      if (')]}⟩⦄'.includes(token)) depth--;
      while (
        activeBinders.length &&
        (activeBinders.at(-1)!.depth > depth ||
          (activeBinders.at(-1)!.depth === depth &&
            (token === '∂' || (!memberships.has(index) && Object.hasOwn(relations, token)))))
      )
        activeBinders.pop();
      const binding = binders.get(index);
      if (binding) return [binding.local];
      const known = notation.get(token);
      if (known) return [known];
      const [first, ...fields] = token.split('.');
      const local = activeBinders.findLast(binding => binding.name === first);
      if (local) return [local.local, ...fields];
      if (bound.has(first)) {
        if (!locals.has(first)) locals.set(first, `$${locals.size}`);
        if (fields.length === 1 && sourceNotation.has(fields[0])) return [fields[0], locals.get(first)!];
        return fields.length ? [locals.get(first)!, ...fields] : [locals.get(first)!];
      }
      return [aliases[first] ?? fields.at(-1) ?? first];
    });
    // Explicitly qualified short constants (such as Real.exp) are useful anchors.
    // Their corresponding source may use an unqualified spelling.
    const qualifiedLeaves = new Set<string>();
    if (!declaration)
      for (const token of tokens) {
        const [first, ...fields] = token.split('.');
        if (fields.length && !bound.has(first) && isSimpleLeanName(token)) qualifiedLeaves.add(fields.at(-1)!);
      }
    const anchors = new Set(
      pattern.filter(
        token =>
          /^[\p{L}_]/u.test(token) &&
          !bound.has(token) &&
          (token.length >= 4 || (token.length === 3 && (declaration || qualifiedLeaves.has(token)))) &&
          !['True', 'False', 'Type', 'Prop', 'Sort', 'forall', 'Exists', 'Iff', 'Membership', 'And', 'Not'].includes(
            token,
          ),
      ),
    );
    // Align the types of the locals that occupy the same position in the normalized conclusion.
    const types = [...locals.keys()].map((name): LocalType | undefined => {
      const type = localTypes.get(name);
      if (!type || ['Type', 'Prop', 'Sort'].includes(type.head)) return undefined;
      if (bound.has(type.head)) return { kind: type.bare ? 'parameter' : 'compound' };
      return { kind: 'named', name: aliases[type.head] ?? type.head.split('.').at(-1)! };
    });
    // Compare conclusion tokens after renaming local variables by first use.
    const patternTokens = normalizeSetUnionPattern(pattern);
    const patternKey = patternTokens.join(' ');
    return {
      head,
      terms,
      anchors,
      patternTokens,
      patternKey,
      types,
      tokens,
      locals,
      localContext: marker < 0 ? '' : clean.slice(0, marker),
      canReverse: simpleOperands,
    };
  };
  const target = shape(goal);
  const targetAnchors = [...target.anchors].sort((a, b) => b.length - a.length).slice(0, 8);
  const needed = Math.min(2, targetAnchors.length);
  const headSymbols = Object.keys(relations).filter(symbol => relations[symbol] === target.head);
  if (target.head === 'Exists') headSymbols.push('∃');
  for (const [reverse, forward] of reversedLeanComparisons)
    if (relations[forward] === target.head) headSymbols.push(reverse);
  const anchorsInSource = targetAnchors.map(term => ({ word: term.toLowerCase(), symbol: sourceNotation.get(term) }));
  // A distinctive notation may stand in for a named constant. Require the
  // complete normalized conclusion for this route, since the operators alone
  // are shared by many different lemmas.
  const notationAnchors = [
    ...new Set(
      target.tokens.flatMap((token, index) => {
        if (token === absoluteValueToken) return [token];
        if (token === '⁻' && target.tokens[index + 1] === '¹') return ['⁻¹'];
        if (token === "''" || token === "⁻¹'") return [token];
        return ['∪', '∩', '⊆', '⊂', '\\', 'ᶜ', '∫', '⟪', '∣', '‖', '•', '∑', '∏'].includes(token) ? [token] : [];
      }),
    ),
  ];
  const notationMatch = (source: string, raw = false) =>
    notationAnchors.length > 0 &&
    notationAnchors.every(
      symbol =>
        source.includes(symbol) ||
        (raw && symbol === absoluteValueToken && (source.includes('|') || source.includes('abs'))) ||
        (symbol === "''" && source.includes('set.image')) ||
        (symbol === "⁻¹'" && source.includes('set.preimage')) ||
        (symbol === '⊆' && source.includes('⊇')) ||
        (symbol === '⊂' && source.includes('⊃')),
    );
  const goalForm = (shape: typeof target, symmetry: boolean) => ({
    ...shape,
    symmetry,
    premises: goalPremiseKeys(shape.localContext, shape.locals),
    specialize: goalSpecialization(shape.patternTokens, shape.canReverse && shape.head === 'Eq'),
  });
  const direct = goalForm(target, false);
  const reversed =
    target.canReverse && (needed > 0 || notationAnchors.length > 0)
      ? goalForm(shape(goal, '', { reverse: true }), true)
      : undefined;
  return {
    mayMatch(source: string) {
      if (!target.head || (!needed && !notationAnchors.length)) return false;
      if (
        headSymbols.length &&
        !headSymbols.some(symbol => source.includes(symbol)) &&
        !source.includes(target.head.toLowerCase())
      )
        return false;
      if (notationMatch(source, true)) return true;
      let matched = 0;
      for (const { word, symbol } of anchorsInSource) {
        if ((source.includes(word) || symbol?.test(source)) && ++matched === needed) return true;
      }
      return false;
    },
    assess(header: string, context: string, shadowedAbs = false) {
      const boundedHeader = header.slice(0, 4000);
      const candidate = shape(boundedHeader, context, { declaration: true, shadowedAbs });
      const matchingHead = Boolean(target.head && target.head === candidate.head);
      const anchors = targetAnchors.filter(term => candidate.anchors.has(term)).length;
      const anchored = needed > 0 && anchors >= needed;
      const allowSubstitution = matchingHead && (anchored || notationMatch(candidate.tokens.join('')));
      const assessForm = (form: typeof direct, exactPattern: boolean) => {
        const substitution = !exactPattern && allowSubstitution ? form.specialize(candidate.patternTokens) : undefined;
        const strength = exactPattern ? 2 : substitution ? 1 : 0;
        const typeScores = strength
          ? candidate.types.map((other, index) => {
              const term = substitution?.get(`$${index}`);
              const variable = term?.length === 1 ? /^\$(\d+)$/u.exec(term[0]) : undefined;
              const type = exactPattern ? form.types[index] : variable ? form.types[Number(variable[1])] : undefined;
              if (!type || !other) return 0;
              // When the goal is abstract in this type, prefer a parametric lemma over
              // a lemma for a particular type such as matrices or a tensor product.
              if (type.kind === 'parameter') return other.kind === 'parameter' ? 2 : -4;
              if (type.kind === 'named' && other.kind === 'named') return type.name === other.name ? 2 : -4;
              return 0;
            })
          : [];
        const typeScore = typeScores.reduce<number>((sum, score) => sum + score, 0);
        // A visible premise is positive evidence, while other premises may still be provable.
        const premiseScore =
          strength && form.premises.size && typeScores.every(score => score >= 0)
            ? 12 * Math.min(2, matchedGoalPremises(boundedHeader, candidate.locals, form.premises, substitution))
            : 0;
        return {
          strength,
          exactPattern,
          specialization: Boolean(substitution),
          symmetry: form.symmetry,
          score: typeScore + premiseScore - (form.symmetry ? 8 : 0),
        };
      };
      let match = assessForm(direct, direct.patternKey === candidate.patternKey);
      if (matchingHead && reversed) {
        const reverseExact = reversed.patternKey === candidate.patternKey;
        if (reverseExact || (!match.exactPattern && allowSubstitution)) {
          const alternative = assessForm(reversed, reverseExact);
          if (
            alternative.strength &&
            (alternative.strength > match.strength ||
              (alternative.strength === match.strength && alternative.score > match.score))
          )
            match = alternative;
        }
      }
      const { score: alignmentScore, exactPattern, specialization, symmetry } = match;
      const score =
        (matchingHead ? 8 : 0) +
        alignmentScore +
        Math.min(8, [...target.terms].filter(term => candidate.terms.has(term)).length);
      return {
        score,
        recalls: matchingHead && (anchored || (notationAnchors.length > 0 && exactPattern) || specialization),
        anchors,
        exactPattern,
        specialization,
        symmetry,
      };
    },
  };
}

const docStopwords = new Set([
  'a',
  'an',
  'are',
  'as',
  'by',
  'for',
  'from',
  'in',
  'is',
  'it',
  'of',
  'on',
  'that',
  'the',
  'their',
  'this',
  'to',
  'with',
]);
const searchWords = (text: string) => text.match(/[\p{L}\p{M}\p{N}]+/gu) ?? [];

/** Source headers are lookup hints, not closed Lean types or proof evidence. */
export function searchMathRetrievalCorpus(
  root: string,
  value: unknown,
  query: string,
  limit = 15,
  goal?: string,
  cache?: MathRetrievalCache,
) {
  return searchMathRetrievalCorpusBatch(root, value, [query], limit, goal, cache).queries[0]!;
}

/** Verify and parse the installed library once for several independent lookups. */
export function searchMathRetrievalCorpusBatch(
  root: string,
  value: unknown,
  queries: readonly string[],
  limit = 15,
  goal?: string,
  cache?: MathRetrievalCache,
) {
  if (!queries.length || queries.length > 8) throw new Error('math_search_invalid_queries');
  if (goal !== undefined && (!goal.trim() || goal.includes('\0') || Buffer.byteLength(goal) > 16_000))
    throw new Error('math_search_invalid_goal');
  type Match = {
    name: string;
    qualifiedName: string;
    sourceLine: number;
    kind: string;
    sourceHeader: string;
    headerTruncated: boolean;
    sourceContext: string;
    contextTruncated: boolean;
    sourceModule: string;
    sourceFile: string;
    packageName: string;
    score: number;
    application?: 'symm';
    generation?: { from: string; type: string; typeTruncated: boolean };
  };
  const compareMatches = (a: Match, b: Match) =>
    b.score - a.score ||
    compare(a.name, b.name) ||
    compare(a.sourceModule, b.sourceModule) ||
    compare(a.sourceFile, b.sourceFile);
  if (nativeProcess) {
    try {
      const packet = nativeProcess.searchRetrievalCorpus(
        root,
        JSON.stringify(corpusSchema.parse(value)),
        queries,
        limit,
        goal,
        cache,
      );
      return JSON.parse(packet) as {
        queries: { query: string; totalMatches: number; truncated: boolean; results: Match[] }[];
      };
    } catch (error) {
      retrievalError(error);
    }
  }
  const rankGoal = goal === undefined ? undefined : goalRanker(goal);
  const parsed = queries.map(query => {
    const reference = leanLookupReference(query);
    const normalized = (reference?.name ?? query).toLowerCase();
    const terms = [...new Set(searchWords(normalized))];
    if ((!terms.length && !(goal && query === '')) || Buffer.byteLength(query) > 256)
      throw new Error('math_search_invalid_query');
    const aliases = new Map<string, Map<string, number>>();
    for (const [rank, declaration] of mathlibTheoremAliases(query).entries()) {
      let names = aliases.get(declaration.module);
      if (!names) aliases.set(declaration.module, (names = new Map()));
      if (!names.has(declaration.name)) names.set(declaration.name, rank);
    }
    const docTerms = terms.filter(term => !docStopwords.has(term));
    return {
      query,
      terms,
      docTerms,
      aliases,
      concepts: mathSearchConcepts(query),
      exact: normalized.trim(),
      rooted: reference?.rooted,
      totalMatches: 0,
      matches: [] as Match[],
    };
  });
  if (!Number.isSafeInteger(limit) || limit < 1 || limit > INSTALLED_CORPUS_POLICY.maxResultLimit)
    throw new Error('math_search_invalid_limit');
  // All sources remain verified; only plausible matches need declaration parsing.
  verifyMathRetrievalCorpusWithVisitor(root, value, source => {
    const text = source.source.toLowerCase();
    const module = source.sourceModule.toLowerCase();
    const goalFile = rankGoal?.mayMatch(text);
    const generated =
      source.packageName === 'mathlib'
        ? mathlibAdditiveTheorems(source.packageRevision, source.sourceModule, source.sha256)
        : undefined;
    const generatedText = generated?.map(({ name, type }) => ({ name: name.toLowerCase(), type: type.toLowerCase() }));
    const generatedGoal = rankGoal && generatedText?.some(entry => rankGoal.mayMatch(entry.type));
    const candidates = parsed.flatMap(query => {
      const lexical =
        query.terms.length > 0 &&
        (query.terms.every(term => text.includes(term) || module.includes(term)) ||
          generatedText?.some(entry =>
            query.terms.every(term => entry.name.includes(term) || entry.type.includes(term) || module.includes(term)),
          ));
      const docs =
        query.docTerms.length >= 2 &&
        text.includes('/--') &&
        query.docTerms.every(term => text.includes(term) || module.includes(term));
      const aliasNames = source.packageName === 'mathlib' ? query.aliases.get(source.sourceModule) : undefined;
      const concepts =
        query.concepts &&
        (query.concepts.mayMatch(text) ||
          generatedText?.some(entry => query.concepts!.mayMatch(`${entry.name} ${entry.type}`)))
          ? query.concepts
          : undefined;
      return lexical || docs || aliasNames || concepts || goalFile || generatedGoal
        ? [{ query, lexical, docs, aliasNames, concepts }]
        : [];
    });
    if (!candidates.length) return;
    // Normalize each declaration once, and release this file's headers after all candidate queries.
    for (const { declaration, translation } of searchDeclarations(source, cache, generated)) {
      const qualifiedName = translation?.name ?? declaration.qualifiedName;
      const displayedName = translation ? qualifiedName.split('.').at(-1)! : declaration.name;
      const name = qualifiedName.toLowerCase();
      const header = (translation?.type ?? declaration.declarationType).toLowerCase();
      const goalContext = translation ? '' : declaration.sourceContext;
      const context = goalContext.toLowerCase();
      const localName = displayedName.toLowerCase();
      const exactGoalHeader = translation
        ? `: ${translation.type}`
        : declaration.declarationType.slice(declaration.name.length);
      const goalHeader =
        (translation ? generatedGoal : goalFile) && declaration.kind === 'theorem' && rankGoal?.mayMatch(header);
      let docWords: Set<string> | undefined;
      let goalMatch: ReturnType<NonNullable<typeof rankGoal>['assess']> | undefined;
      let conceptText: string | undefined;
      let conceptSurfaces: ReturnType<typeof mathConceptSurfaces> | undefined;
      for (const { query: candidate, lexical, docs, aliasNames, concepts } of candidates) {
        const { terms, exact, matches } = candidate;
        const exactName = name === exact || (!candidate.rooted && localName === exact);
        const aliasRank = aliasNames?.get(qualifiedName);
        const lexicalMatch =
          lexical &&
          terms.every(
            term => name.includes(term) || header.includes(term) || context.includes(term) || module.includes(term),
          );
        const docsMatch =
          docs &&
          !translation &&
          declaration.docComment &&
          candidate.docTerms.every(
            term =>
              (docWords ??= new Set(searchWords(declaration.docComment!.toLowerCase()))).has(term) ||
              name.includes(term) ||
              header.includes(term) ||
              module.includes(term),
          ) &&
          candidate.docTerms.some(term => docWords!.has(term));
        const conceptScore = concepts?.mayMatch((conceptText ??= name + ' ' + header + ' ' + context))
          ? concepts.score((conceptSurfaces ??= mathConceptSurfaces(name, header, context)))
          : 0;
        const useGoal = lexicalMatch || docsMatch || conceptScore || exactName || aliasRank !== undefined || goalHeader;
        if (rankGoal && useGoal)
          goalMatch ??= rankGoal.assess(exactGoalHeader, goalContext, !translation && declaration.shadowedAbs);
        const goalRecall = goalHeader && goalMatch?.recalls;
        if (!(lexicalMatch || docsMatch || conceptScore || exactName || aliasRank !== undefined || goalRecall))
          continue;
        candidate.totalMatches++;
        const goalScore = goalMatch?.score ?? 0;
        const lexicalScore = terms.reduce(
          (sum, term) =>
            sum +
            (name.includes(term)
              ? 4
              : header.includes(term)
                ? 2
                : context.includes(term) || module.includes(term)
                  ? 1
                  : 0),
          0,
        );
        const score = exactName
          ? (name === exact ? 11_000 : 10_000) + lexicalScore + goalScore
          : aliasRank !== undefined
            ? 5_000 - aliasRank
            : goalRecall && goalMatch?.exactPattern
              ? 2_000 + lexicalScore + goalScore
              : goalRecall && goalMatch?.specialization
                ? 1_500 + lexicalScore + goalScore
                : conceptScore
                  ? 120 + conceptScore + Math.min(lexicalScore, 4) + goalScore + (docsMatch ? 5 : 0)
                  : docsMatch || lexicalMatch
                    ? 100 + lexicalScore + goalScore + (docsMatch ? 14 : 0)
                    : goalScore + goalMatch!.anchors * 4;
        matches.push({
          name: displayedName,
          qualifiedName,
          sourceLine: declaration.sourceLine,
          kind: declaration.kind,
          sourceHeader: declaration.declarationType.slice(0, 800),
          headerTruncated: declaration.declarationType.length > 800,
          sourceContext: declaration.sourceContext,
          contextTruncated: declaration.contextTruncated,
          sourceModule: source.sourceModule,
          sourceFile: source.sourceFile,
          packageName: source.packageName,
          score,
          ...(goalMatch?.symmetry ? { application: 'symm' as const } : {}),
          ...(translation
            ? {
                generation: {
                  from: translation.from,
                  type: translation.type.slice(0, 800),
                  typeTruncated: translation.type.length > 800,
                },
              }
            : {}),
        });
        if (matches.length === 2 * limit) {
          matches.sort(compareMatches);
          matches.length = limit;
        }
      }
    }
  });
  const budget = Math.floor((24_000 - 64) / queries.length);
  return {
    queries: parsed.map(({ query, totalMatches, matches }) => {
      const result = { query, totalMatches, truncated: false, results: [] as Match[] };
      matches.sort(compareMatches);
      for (const match of matches.slice(0, limit)) {
        result.results.push(match);
        const fits = () => Buffer.byteLength(JSON.stringify(result)) <= budget;
        // Keep the first declaration useful when multibyte context exceeds its query budget.
        if (result.results.length === 1) {
          while (!fits() && match.sourceContext.length) {
            match.sourceContext = match.sourceContext.slice(0, Math.floor(match.sourceContext.length / 2));
            match.contextTruncated = true;
          }
          while (!fits() && match.sourceHeader.length) {
            match.sourceHeader = match.sourceHeader.slice(0, Math.floor(match.sourceHeader.length / 2));
            match.headerTruncated = true;
          }
          while (!fits() && match.generation?.type.length) {
            match.generation.type = match.generation.type.slice(0, Math.floor(match.generation.type.length / 2));
            match.generation.typeTruncated = true;
          }
        }
        if (!fits()) {
          result.results.pop();
          break;
        }
      }
      result.truncated = result.results.length < totalMatches;
      return result;
    }),
  };
}
