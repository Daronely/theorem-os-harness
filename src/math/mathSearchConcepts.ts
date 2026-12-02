import { isSimpleLeanName, leanConclusionTokens, leanSurfaceTokens, leanTopLevelTokenIndexes } from './leanSyntax';

/** Match reusable mathematical terms against Lean names and signatures. */
const concepts: readonly { prose: RegExp; lean: readonly string[] }[] = [
  { prose: /闭包|\bclosure\b/giu, lean: ['closure'] },
  { prose: /闭集|封闭|闭的|是闭|闭且|\bclosed\b/giu, lean: ['isclosed', 'closed'] },
  { prose: /紧集|紧子集|紧的|紧性|\bcompact\b/giu, lean: ['iscompact', 'compact'] },
  { prose: /豪斯多夫|豪斯道夫|\bhausdorff\b/giu, lean: ['t2space', 'hausdorff'] },
  { prose: /连续|\bcontinu(?:ous|ity)\b/giu, lean: ['continuous'] },
  { prose: /复合|\b(?:compose[ds]?|composition)\b/giu, lean: ['comp', '∘'] },
  { prose: /像集|的像|映为|映成|变成|\bimage\b/giu, lean: ['image', "''"] },
  { prose: /有界|\bbounded\b/giu, lean: ['isbounded', 'bounded'] },
  { prose: /行列式|\bdeterminants?\b/giu, lean: ['det'] },
  { prose: /矩阵|方阵|\bmatri(?:x|ces)\b/giu, lean: ['matrix'] },
  { prose: /转置|\btranspos(?:e[ds]?|ition)\b/giu, lean: ['transpose', 'ᵀ'] },
  { prose: /乘积|相乘|\b(?:products?|multiplication|multiplied)\b/giu, lean: ['mul', '*'] },
  { prose: /有限集(?:合)?|\b(?:finite sets?|finsets?)\b/giu, lean: ['finset'] },
  { prose: /并集|集合的并|\bunion\b/giu, lean: ['union', '∪'] },
  { prose: /交集|\bintersection\b/giu, lean: ['inter', '∩'] },
  { prose: /基数|元素个数|\bcardinalit(?:y|ies)\b/giu, lean: ['card', '#'] },
  { prose: /有限子集|包含于|\b(?:finite subsets?|is a subset of|contained in)\b/giu, lean: ['subset', '⊆'] },
  { prose: /积分|\bintegrals?\b/giu, lean: ['integral', '∫'] },
  { prose: /可积|\bintegrable\b/giu, lean: ['integrable'] },
  { prose: /勒贝格|\blebesgue\b/giu, lean: ['measuretheory', 'integrable'] },
  { prose: /和的|之和|相加|加法|\b(?:addition|sums?|additive|plus)\b/giu, lean: ['add', '+', 'sum'] },
  { prose: /的差|相减|减法|\b(?:subtraction|difference|minus)\b/giu, lean: ['sub', '-'] },
  { prose: /测度|\bmeasures?\b/giu, lean: ['measure', 'measuretheory', 'outermeasure'] },
  {
    prose:
      /至多|不超过|小于等于|有序|\b(?:at most|no greater than|does not exceed|bounded by|less than or equal|ordered)\b/giu,
    lean: ['le', '≤', 'mono'],
  },
  { prose: /几乎处处|\balmost everywhere\b/giu, lean: ['ae', 'ᵐ'] },
  { prose: /最大公约数|最大公因数|\b(?:greatest common (?:divisor|factor)|gcd)\b/giu, lean: ['gcd'] },
  { prose: /线性组合|\blinear combination\b/giu, lean: ['linearcombination', 'gcda', 'gcdb'] },
  { prose: /整数|\bintegers?\b/giu, lean: ['int', 'ℤ'] },
  { prose: /内积|\binner products?\b/giu, lean: ['inner', '⟪'] },
  { prose: /范数|\b(?:norms?|cauchy[–— -]+schwarz)\b/giu, lean: ['norm', '‖'] },
  { prose: /柯西[–— -]?施瓦茨|\bcauchy[–— -]+schwarz\b/giu, lean: ['le', '≤'] },
  { prose: /平方根|根号|\bsquare root\b/giu, lean: ['sqrt', '√'] },
  { prose: /无理数|\birrational\b/giu, lean: ['irrational'] },
  { prose: /根号\s*二|平方根\s*二|二的平方根|根号\s*2|平方根\s*2|\bsquare root of (?:two|2)\b/giu, lean: ['two', '2'] },
];

const leanWords = /ᵐ|ᵀ|[\p{L}\p{M}\p{N}]+|''|[∘∪∩⊆⊇#∫*+≤‖⟪√-]/gu;
const genericEnglish =
  /\b(?:a|an|the|of|to|in|on|is|are|at|for|by|or|and|its|their|every|any|under|two|equal|equals|one|sets?|subsets?|maps?|functions?|inequality|if|only|be|show|that|can|written|as|express|which|with|taking|produces|results)\b/gi;

export function mathConceptSurfaces(name: string, header: string, context: string) {
  const parts = name.split('.');
  const localWords: string[] = parts.at(-1)!.match(leanWords) ?? [];
  return {
    parts,
    localWords,
    nameWords: new Set(name.match(leanWords) ?? []),
    headerWords: new Set(header.match(leanWords) ?? []),
    contextWords: new Set(context.match(leanWords) ?? []),
    header,
  };
}

function relationPreference(query: string) {
  const iff = /当且仅当|充要条件|\bif and only if\b/iu.test(query);
  const equality = /等于|相等|线性组合|\b(?:equals?|equal to|linear combination)\b/iu.test(query);
  const order =
    /至多|不超过|小于等于|有序|柯西[–— -]?施瓦茨|\b(?:at most|no greater than|does not exceed|less than or equal|ordered|cauchy[–— -]+schwarz)\b/iu.test(
      query,
    );
  if (!iff && !equality && !order) return undefined;
  return (tokens: string[]) => {
    const outer = leanTopLevelTokenIndexes(tokens).map(index => tokens[index]);
    const hasIff = outer.includes('↔') || outer.includes('<->');
    const hasEquality = outer.includes('=') && !outer.includes('ᵐ');
    const hasOrder = outer.some(token => ['≤', '≥', '<=', '>='].includes(token)) && !outer.includes('ᵐ');
    if (iff) return hasIff ? 16 + (equality && hasEquality ? 6 : 0) : -12;
    if (order) return hasOrder && !hasIff ? 16 : -12;
    return hasEquality && !hasIff ? 16 : -12;
  };
}

/** Does the prose select one particular operand of a binary set operation? */
function subsetProjection(query: string) {
  const sides = query.split(/包含于|\b(?:is a subset of|(?:is )?contained in)\b/iu);
  if (sides.length !== 2 || /不包含|并非|不是|\b(?:not|unless|if)\b/iu.test(query)) return;
  for (const compound of [0, 1]) {
    const operand = sides[1 - compound];
    const ordinal = [...operand.matchAll(/第([一二])个(?:有限)?集|\b(first|second) (?:finite )?set\b/giu)];
    if (ordinal.length !== 1) continue;
    const operation = [...sides[compound].matchAll(/并集|交集|\b(?:union|intersection)\b/giu)];
    if (operation.length !== 1 || /并集|交集|\b(?:union|intersection)\b/iu.test(operand)) continue;
    const operator = /并集|union/iu.test(operation[0][0]) ? '∪' : '∩';
    const index = ordinal[0][1] === '一' || ordinal[0][2]?.toLowerCase() === 'first' ? 0 : 2;
    return (tokens: string[]) => {
      if (tokens.length !== 5) return false;
      // Read both spellings of inclusion in subset-to-superset order.
      const rel = tokens.findIndex(t => t === '⊆' || t === '⊇');
      if (rel < 0) return false;
      const sides = [tokens.slice(0, rel), tokens.slice(rel + 1)];
      if (tokens[rel] === '⊇') sides.reverse();
      const [a, op, b] = sides[compound];
      return (
        sides[1 - compound].length === 1 &&
        op === operator &&
        isSimpleLeanName(a) &&
        isSimpleLeanName(b) &&
        a !== b &&
        sides[compound][index] === sides[1 - compound][0]
      );
    };
  }
}

export function mathSearchConcepts(query: string) {
  const matched = concepts.filter(({ prose }) => [...query.matchAll(prose)].length > 0);
  if (matched.length < 2) return undefined;
  if (!/\p{Script=Han}/u.test(query)) {
    const remaining = matched.reduce((text, { prose }) => text.replace(prose, ' '), query);
    const otherWords = remaining.replace(genericEnglish, '').match(/[a-z]{3,}/gi) ?? [];
    if (otherWords.length >= matched.length) return undefined;
  }

  // Two matching concepts must give independent evidence, rather than letting
  // one word fulfill several different parts of the query.
  const projection = subsetProjection(query);
  const distinct = [...new Map(matched.map(({ lean }) => [lean.join('\0'), lean])).values()].map(group =>
    projection && group.includes('⊆') ? [...group, '⊇'] : group,
  );
  const relation = relationPreference(query);
  // For an explicitly described sum, keep the order of concepts on the left of "equals".
  // Shared concepts such as "cardinality" cannot distinguish the two operands.
  const equals = /等于|相等|\bequals?\b/iu.exec(query);
  const lhs = equals && query.slice(0, equals.index);
  const sumMentions =
    lhs && /相加|之和|\b(?:plus|sum)\b/iu.test(lhs)
      ? matched.flatMap(({ prose, lean }) => {
          const positions = [...lhs.matchAll(prose)];
          return positions.length === 1 ? [{ offset: positions[0].index, lean }] : [];
        })
      : [];
  const integral = distinct.some(group => group.includes('∫'));
  const ae = distinct.some(group => group.includes('ᵐ'));
  const aeEquality = /几乎处处\s*相等|\b(?:equal almost everywhere|almost everywhere equal)\b/iu.test(query);
  const aeOrder =
    /几乎处处\s*(?:有序|不超过|小于等于)|\b(?:ordered almost everywhere|almost everywhere ordered)\b/iu.test(query);
  const subset = distinct.some(group => group.includes('⊆'));
  const inner = /内积|\binner products?\b/iu.test(query) && distinct.some(group => group.includes('‖'));
  return {
    mayMatch(text: string) {
      return distinct.every(group => group.some(word => text.includes(word)));
    },
    score({ parts, localWords, nameWords, headerWords, contextWords, header }: ReturnType<typeof mathConceptSurfaces>) {
      const primary = new Set<string>();
      const named = new Set<string>();
      let score = 0;
      for (const group of distinct) {
        const nameWord = group.find(word => nameWords.has(word));
        const headerWord = group.find(word => headerWords.has(word));
        const word = nameWord ?? headerWord;
        if (word) {
          primary.add(word);
          const localWord = group.find(word => localWords.includes(word));
          if (localWord) named.add(localWord);
          score += localWord ? 10 : nameWord && headerWord ? 10 : headerWord ? 7 : 3;
        } else if (!group.some(word => contextWords.has(word))) return 0;
      }
      if (primary.size < Math.max(2, distinct.length - 1)) return 0;
      if (relation || integral || ae || subset || inner) {
        const tokens = leanSurfaceTokens(header);
        const colon = leanTopLevelTokenIndexes(tokens).find(index => tokens[index] === ':');
        if (colon !== undefined) {
          const { tokens: conclusion, start } = leanConclusionTokens(tokens.slice(colon + 1));
          const hypotheses = tokens.slice(0, colon + 1 + start);
          score += relation?.(conclusion) ?? 0;
          if (projection?.(conclusion)) {
            score += 24;
            const family = distinct.some(group => group.includes('finset')) ? 'finset' : 'set';
            if (parts[0] === family || headerWords.has(family)) score += 6;
          }
          if (sumMentions.length >= 2) {
            const outer = leanTopLevelTokenIndexes(conclusion);
            const eq = outer.find(i => conclusion[i] === '=');
            const plus = eq === undefined ? [] : outer.filter(i => i < eq && conclusion[i] === '+');
            if (plus.length === 1 && !outer.some(i => conclusion[i] === '↔' || conclusion[i] === '<->')) {
              const words = (tokens: string[]) => new Set(tokens.join(' ').match(leanWords) ?? []);
              const left = words(conclusion.slice(0, plus[0]));
              const right = words(conclusion.slice(plus[0] + 1, eq));
              const offsets = (a: Set<string>, b: Set<string>) =>
                sumMentions
                  .filter(({ lean }) => lean.some(t => a.has(t)) && !lean.some(t => b.has(t)))
                  .map(m => m.offset);
              const first = offsets(left, right),
                second = offsets(right, left);
              if (first.length && second.length && Math.max(...first) < Math.min(...second)) score++;
            }
          }
          if (integral && conclusion.includes('∫')) score += 9;
          if (ae && hypotheses.includes('ᵐ')) {
            score += 8;
            if (
              hypotheses.some(
                (token, index) =>
                  token === 'ᵐ' &&
                  ((aeEquality && hypotheses[index - 1] === '=') || (aeOrder && hypotheses[index - 1] === '≤')),
              )
            )
              score += 12;
          }
          if (
            subset &&
            hypotheses.some(
              (token, index) =>
                token === '⊆' &&
                conclusion.includes(hypotheses[index - 1]) &&
                conclusion.includes(hypotheses[index + 1]),
            )
          )
            score += 9;
          if (inner && contextWords.has('innerproductspace')) score += 6;
          if (inner && /^‖\s*⟪[^⟫]*⟫\s*‖\s*≤/u.test(conclusion.join(' '))) score += 8;
        }
      }
      return Math.max(1, score + 5 * distinct.length - 5 * (localWords.length - named.size) - 5 * (parts.length - 1));
    },
  };
}
