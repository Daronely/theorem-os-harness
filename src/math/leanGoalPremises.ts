import {
  isSimpleLeanName,
  leanConclusionTokens,
  leanSurfaceTokens,
  leanTopLevelTokenIndexes,
  reversedLeanComparisons,
} from './leanSyntax';

type ConclusionLocals = ReadonlyMap<string, string>;
type Substitution = ReadonlyMap<string, readonly string[]>;
const comparisons = new Set(['=', '≠', '<', '≤', '∈', '∉', '⊆', '⊂', '∣', ...reversedLeanComparisons.keys()]);
// These tokens can extend the scope of an operand past a following infix operator.
const scopeTokens = new Set([
  '→',
  '->',
  '↔',
  '<->',
  '∨',
  '∀',
  'forall',
  '∃',
  'exists',
  '∃!',
  'fun',
  'λ',
  'let',
  'if',
  'match',
  'by',
  'show',
  ':',
  ',',
]);

function unwrap(tokens: string[]): string[] {
  while (tokens[0] === '(' && tokens.at(-1) === ')' && leanTopLevelTokenIndexes(tokens).length === 2)
    tokens = tokens.slice(1, -1);
  return tokens;
}

/** Use the same free-variable alignment for premises as for the matched conclusion. */
function premiseKey(premise: string[], locals: ConclusionLocals, substitution?: Substitution) {
  const tokens = unwrap(premise);
  if (tokens.length < 2) return undefined;
  let quantified = '';
  let binder = -1;
  if (tokens[0] === '∀' || tokens[0] === 'forall') {
    // Handle the common `∀ i, ...` and `∀ i ∈ s, ...` forms, including shadowing.
    const name = tokens[1];
    if (!isSimpleLeanName(name) || name.includes('.') || ![',', '∈'].includes(tokens[2])) return undefined;
    binder = 1;
    quantified = name;
  }
  let hasSharedLocal = false;
  const pattern: string[] = [];
  for (const [index, token] of tokens.entries()) {
    if (index === 0 && binder !== -1) {
      pattern.push('∀');
      continue;
    }
    if (token === '->') {
      pattern.push('→');
      continue;
    }
    if (token === '<=') {
      pattern.push('≤');
      continue;
    }
    if (token === '>=') {
      pattern.push('≥');
      continue;
    }
    const [name, ...fields] = token.split('.');
    if (name === quantified && index >= binder) {
      pattern.push(['$q', ...fields].join('.'));
      continue;
    }
    const local = locals.get(name);
    if (!local) {
      pattern.push(token);
      continue;
    }
    hasSharedLocal = true;
    const term = substitution?.get(local) ?? [local];
    if (term.length === 1) {
      pattern.push([term[0], ...fields].join('.'));
    } else {
      if (fields.length) return undefined;
      const wrapped = tokens[index - 1] === '(' && tokens[index + 1] === ')';
      pattern.push(...(wrapped ? term : ['(', ...term, ')']));
    }
  }
  if (!hasSharedLocal) return undefined;
  // In simple comparisons an entire operand can have optional parentheses.
  if (binder === -1) {
    const top = leanTopLevelTokenIndexes(pattern);
    const operators = top.filter(index => comparisons.has(pattern[index]));
    if (
      operators.length === 1 &&
      !top.some(index => scopeTokens.has(pattern[index]) || ['∧', '¬'].includes(pattern[index]))
    ) {
      const index = operators[0];
      const left = unwrap(pattern.slice(0, index));
      const right = unwrap(pattern.slice(index + 1));
      const reverse = reversedLeanComparisons.get(pattern[index]);
      if (reverse) return [...right, reverse, ...left].join(' ');
      return [...left, pattern[index], ...right].join(' ');
    }
  }
  return pattern.join(' ');
}

/** Printed Lean local hypotheses, including indented type continuations. */
export function goalPremiseKeys(context: string, locals: ConclusionLocals) {
  const declarations = [
    ...context.matchAll(/^[ \t]*([\p{L}\p{M}\p{N}_'†✝]+(?:[ \t]+[\p{L}\p{M}\p{N}_'†✝]+)*)[ \t]*:[ \t]*/gmu),
  ];
  const keys = new Set<string>();
  for (const [index, declaration] of declarations.entries()) {
    const names = declaration[1].split(/\s+/u);
    if (names.some(name => locals.has(name))) continue;
    const type = context.slice(declaration.index + declaration[0].length, declarations[index + 1]?.index);
    // Keep the whole hypothesis as well as facts obtainable by And.left / And.right.
    const pending = [leanSurfaceTokens(type)];
    while (pending.length) {
      const tokens = unwrap(pending.pop()!);
      const key = premiseKey(tokens, locals);
      if (key) keys.add(key);
      const top = leanTopLevelTokenIndexes(tokens);
      if (top.some(i => scopeTokens.has(tokens[i]))) continue;
      let start = 0;
      for (const i of top)
        if (tokens[i] === '∧') {
          pending.push(tokens.slice(start, i));
          start = i + 1;
        }
      if (start) pending.push(tokens.slice(start));
    }
  }
  return keys;
}

/** Match written binder types and arrow premises. Instance synthesis remains Lean's job. */
export function matchedGoalPremises(
  header: string,
  locals: ConclusionLocals,
  available: ReadonlySet<string>,
  substitution?: Substitution,
) {
  const matched = new Set<string>();
  const record = (tokens: string[]) => {
    const key = premiseKey(tokens, locals, substitution);
    if (key && available.has(key)) matched.add(key);
  };
  const binders = (tokens: string[]) => {
    const top = leanTopLevelTokenIndexes(tokens);
    for (let index = 0; index + 1 < top.length; index++) {
      const start = top[index];
      if (!'({⦃'.includes(tokens[start])) continue;
      const body = tokens.slice(start + 1, top[++index]);
      const colon = body.indexOf(':');
      if (colon < 1 || body.slice(0, colon).some(name => !isSimpleLeanName(name) || locals.has(name))) continue;
      record(body.slice(colon + 1));
    }
  };
  const tokens = leanSurfaceTokens(header);
  const colon = leanTopLevelTokenIndexes(tokens).find(index => tokens[index] === ':');
  if (colon !== undefined) {
    binders(tokens.slice(0, colon));
    leanConclusionTokens(tokens.slice(colon + 1), (kind, prefix) => {
      if (kind === 'forall') binders(prefix);
      else record(prefix);
    });
  }
  return matched.size;
}
