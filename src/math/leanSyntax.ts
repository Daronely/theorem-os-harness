/** Ordinary unquoted declaration names, consistent with the source inspector. */
export const isSimpleLeanName = (value: unknown): value is string =>
  typeof value === 'string' && /^[\p{L}_][\p{L}\p{M}\p{N}_'?!]*(?:\.[\p{L}_][\p{L}\p{M}\p{N}_'?!]*)*$/u.test(value);

/** `_root_.` qualifies a Lean reference; it is not part of the constant's name. */
export const leanNameWithoutRoot = (name: string): string => name.replace(/^_root_\./u, '');

/** Recognize a single pasted declaration reference, without interpreting Lean expressions. */
export function leanLookupReference(query: string) {
  const reference = query
    .trim()
    .replace(/^#check\s+/u, '')
    .replace(/^@/u, '');
  if (!isSimpleLeanName(reference)) return undefined;
  const rooted = reference.startsWith('_root_.');
  return { name: leanNameWithoutRoot(reference), rooted };
}

/** Ordinary qualified names explicitly written in prose; preserve first mention and normalize root prefixes. */
export function qualifiedLeanReferences(text: string): string[] {
  return [
    ...new Set(
      [
        ...text.matchAll(
          /(?<![\p{L}\p{M}\p{N}_'?!\.])[\p{L}_][\p{L}\p{M}\p{N}_'?!]*(?:\.[\p{L}_][\p{L}\p{M}\p{N}_'?!]*)+/gu,
        ),
      ].map(match => match[0].replace(/^_root_\./u, '')),
    ),
  ];
}

/** Mask comments and string literals while preserving line boundaries and source offsets. */
export function maskLeanCommentsAndStrings(
  source: string,
  onDocComment?: (start: number, end: number) => void,
): string {
  return maskLeanText(source, true, onDocComment);
}

export const MAX_LEAN_EXPECTED_TYPE_BYTES = 24_000;

/** Convert a pasted declaration signature to a type term. Lean still checks the type and universe parameters. */
export function parseLeanDeclarationType(
  type: string,
  declarationNames: readonly string[],
): { type: string; universes?: string[] } {
  const masked = maskLeanCommentsAndStrings(type);
  const first = masked.search(/\S/u);
  if (first < 0) return { type };
  const nameStart = masked.startsWith('_root_.', first) ? first + '_root_.'.length : first;
  const name = declarationNames.map(leanNameWithoutRoot).find(candidate => {
    const end = nameStart + candidate.length;
    return (
      masked.startsWith(candidate, nameStart) && (masked.startsWith('.{', end) || /[\s:([{⦃]/u.test(masked[end] ?? ''))
    );
  });
  let start = name ? nameStart + name.length : first;
  let universes: string[] | undefined;
  if (name && masked.startsWith('.{', start)) {
    const end = masked.indexOf('}', start + 2);
    if (end < 0) return { type };
    universes = masked
      .slice(start + 2, end)
      .trim()
      .split(/\s*,\s*/u);
    if (!universes.every(universe => isSimpleLeanName(universe) && !universe.includes('.'))) return { type };
    start = end + 1;
  }
  const pairs: Readonly<Record<string, string>> = { '(': ')', '[': ']', '{': '}', '⦃': '⦄', '⟨': '⟩' };
  const closing: string[] = [];
  for (let position = start; position < masked.length; position++) {
    const character = masked[position]!;
    if (!closing.length && character === ':' && masked[position + 1] !== '=') {
      // Removing binder comments prevents a trailing line comment from swallowing the inserted comma.
      const binders = maskLeanComments(type.slice(start, position)).trim();
      const conclusion = type.slice(position + 1).trimEnd();
      if (!conclusion.trimStart()) return { type };
      // Lean uses the first line's indentation to distinguish a local binding's value from its body.
      const multiline = /[\r\n]/u.test(conclusion);
      const body = multiline ? conclusion : conclusion.trimStart();
      return { type: binders ? `∀ ${binders},${multiline ? '' : ' '}${body}` : body, ...(universes && { universes }) };
    }
    if (character === closing.at(-1)) closing.pop();
    else if (Object.hasOwn(pairs, character) && (closing.length || character !== '⟨')) closing.push(pairs[character]!);
    else if (!closing.length && !/\s/u.test(character)) return { type };
  }
  return { type };
}

/** Ordinary source scopes are lookup hints; Lean remains the authority on elaborated names.
 * A `mutual` block is closed by a bare `end` too, so it is tracked as a scope that opens no namespace. */
export const leanScopeCommands = (cleaned: string) =>
  cleaned.matchAll(
    /^[ \t]*(?:(?:noncomputable|public|private|meta)[ \t]+)*(namespace|section|mutual|end|variable|open)(?:[ \t]+([^\n]*))?[ \t]*\r?$/gmu,
  );

export type LeanScope = { kind: 'namespace' | 'section' | 'mutual'; name: string };
export function updateLeanScopes(scopes: LeanScope[], kind: string, name = ''): void {
  if (kind === 'namespace' || kind === 'section') scopes.push({ kind, name });
  else if (kind === 'mutual') scopes.push({ kind, name: '' });
  else if (kind === 'end') scopes.pop();
}
export const leanScopeNamespace = (scopes: readonly LeanScope[]) =>
  scopes
    .filter(scope => scope.kind === 'namespace')
    .map(scope => scope.name)
    .join('.');

/** Preserve string-valued definitions when preparing a statement-only snapshot. */
export function maskLeanComments(source: string): string {
  return maskLeanText(source, false);
}

/** Equivalent comparison spelling when the two operands exchange places. */
export const reversedLeanComparisons = new Map([
  ['>', '<'],
  ['≥', '≤'],
  ['>=', '≤'],
  ['⊇', '⊆'],
  ['⊃', '⊂'],
]);

/** Tokens used for ranking printed Lean types. */
export const leanSurfaceTokens = (value: string): string[] =>
  // Unicode classifies ᶜ as a letter, but Mathlib uses it as a postfix operator.
  value.replaceAll('ᶜ', ' ᶜ ').match(/[\p{L}_][\p{L}\p{M}\p{N}_'.]*|\d+|⁻¹'|''|<->|->|<=|>=|\S/gu) ?? [];

export function leanTopLevelTokenIndexes(tokens: readonly string[]): number[] {
  const indexes: number[] = [];
  let depth = 0;
  for (const [index, token] of tokens.entries()) {
    if ('([{⟨⦃'.includes(token)) {
      if (depth === 0) indexes.push(index);
      depth++;
    } else if (')]}⟩⦄'.includes(token)) {
      depth--;
      if (depth === 0) indexes.push(index);
    } else if (depth === 0) indexes.push(index);
  }
  return indexes;
}

/** Return the final proposition and how many leading tokens it consumes. */
export function leanConclusionTokens(
  tokens: string[],
  onPrefix?: (kind: 'forall' | 'arrow', tokens: string[]) => void,
) {
  let start = 0;
  while (tokens.length) {
    const indexes = leanTopLevelTokenIndexes(tokens);
    if (tokens[0] === '(' && tokens.at(-1) === ')' && indexes.length === 2) {
      tokens = tokens.slice(1, -1);
      start++;
      continue;
    }
    if (tokens[0] === '∀' || tokens[0] === 'forall') {
      const comma = indexes.find(index => tokens[index] === ',');
      if (comma === undefined) break;
      if (onPrefix) onPrefix('forall', tokens.slice(1, comma));
      tokens = tokens.slice(comma + 1);
      start += comma + 1;
      continue;
    }
    if (
      tokens[0] === '∃' ||
      tokens[0] === 'exists' ||
      indexes.some(index => tokens[index] === '↔' || tokens[index] === '<->')
    )
      break;
    const arrow = indexes.find(index => tokens[index] === '→' || tokens[index] === '->');
    if (arrow === undefined) break;
    if (onPrefix) onPrefix('arrow', tokens.slice(0, arrow));
    tokens = tokens.slice(arrow + 1);
    start += arrow + 1;
  }
  return { tokens, start };
}

function maskLeanText(
  source: string,
  maskStrings: boolean,
  onDocComment?: (start: number, end: number) => void,
): string {
  const chunks: string[] = [];
  let visibleStart = 0;
  let hiddenStart = -1;
  let blockDepth = 0;
  let lineComment = false;
  let quote = false;
  let escaped = false;
  const beginHidden = (index: number) => {
    chunks.push(source.slice(visibleStart, index));
    hiddenStart = index;
  };
  const endHidden = (index: number) => {
    chunks.push(source.slice(hiddenStart, index).replace(/[^\r\n]+/g, text => ' '.repeat(text.length)));
    visibleStart = index;
    hiddenStart = -1;
  };
  for (let index = 0; index < source.length; index++) {
    const current = source[index];
    const next = source[index + 1];
    if (lineComment) {
      if (current === '\n') {
        lineComment = false;
        endHidden(index + 1);
      }
    } else if (blockDepth) {
      if (current === '/' && next === '-') {
        blockDepth++;
        index++;
      } else if (current === '-' && next === '/') {
        if (--blockDepth === 0) {
          if (onDocComment && source.startsWith('/--', hiddenStart)) onDocComment(hiddenStart, index + 2);
          endHidden(index + 2);
        }
        index++;
      }
    } else if (quote) {
      if (escaped) escaped = false;
      else if (current === '\\') escaped = true;
      else if (current === '"') {
        quote = false;
        if (maskStrings) endHidden(index + 1);
      }
    } else if (current === '-' && next === '-') {
      beginHidden(index);
      lineComment = true;
      index++;
    } else if (current === '/' && next === '-') {
      beginHidden(index);
      blockDepth = 1;
      index++;
    } else if (current === '"') {
      if (maskStrings) beginHidden(index);
      quote = true;
    }
  }
  if (hiddenStart >= 0) endHidden(source.length);
  chunks.push(source.slice(visibleStart));
  return chunks.join('');
}
