import topics from '../../resources/theorem-os-library/search-topics.json';

// Browser-safe, finite topic vocabulary for the installed mathematical content.
// Declaration names/types still use literal search.
const {
  aliases,
  concepts,
  moduleConcepts,
}: {
  aliases: Record<string, readonly string[]>;
  concepts: Record<string, readonly string[]>;
  moduleConcepts: Record<string, readonly string[]>;
} = topics;
const words = [
  ...Object.entries(concepts).flatMap(([concept, phrases]) => phrases.map(phrase => ({ phrase, concept }))),
  ...topics.filler.map(phrase => ({ phrase, concept: '' })),
].sort((left, right) => right.phrase.length - left.phrase.length);
const normalize = (query: string) => query.toLowerCase().trim().replace(/\s+/gu, ' ');
function queryConcepts(query: string) {
  let rest = normalize(query),
    unknown = false;
  const found = new Set<string>();
  while (rest) {
    rest = rest.replace(/^[\s,，。?？、]+/u, '');
    if (!rest) break;
    const word = words.find(
      ({ phrase }) =>
        rest.startsWith(phrase) && (!/[a-z\d]$/u.test(phrase) || !/^[a-z\d_]/u.test(rest.slice(phrase.length))),
    );
    if (word) {
      if (word.concept) found.add(word.concept);
      rest = rest.slice(word.phrase.length);
    } else {
      unknown = true;
      // Retain the failure for matching, but still find related known concepts for suggestions.
      rest = rest.slice(/^[a-z\d_.]+/u.exec(rest)?.[0].length ?? 1);
    }
  }
  return { found: [...found], unknown };
}

/** A recognized topic opens the module overview; it does not identify a particular interface. */
export function matchesInstalledLibraryModuleAlias(name: string, query: string): boolean {
  if (Object.hasOwn(aliases, name) && aliases[name].includes(normalize(query))) return true;
  const { found, unknown } = queryConcepts(query);
  return (
    !unknown &&
    found.length > 0 &&
    Object.hasOwn(moduleConcepts, name) &&
    found.every(concept => moduleConcepts[name].includes(concept))
  );
}

const suggestions = [
  { zh: '尾概率 独立', en: 'independent tail bounds', concepts: ['tail', 'independent', 'chernoff', 'hoeffding'] },
  { zh: '递推数列求和', en: 'recurrence sums', concepts: ['recurrence', 'sequence', 'sum'] },
  { zh: '拉格朗日插值', en: 'Lagrange interpolation', concepts: ['interpolation'] },
  { zh: '柯西不等式', en: 'Cauchy-Schwarz inequality', concepts: ['cauchy', 'amgm'] },
  { zh: '最长公共子序列', en: 'longest common subsequence', concepts: ['editDistance', 'subsequence'] },
  { zh: '相对熵', en: 'relative entropy', concepts: ['divergence'] },
];
/** Related supported queries, never generated answers or declarations. */
export function installedLibraryQuerySuggestions(query: string): { zh: string; en: string }[] {
  const { found } = queryConcepts(query);
  return suggestions
    .map((suggestion, index) => ({
      ...suggestion,
      index,
      score: suggestion.concepts.filter(concept => found.includes(concept)).length,
    }))
    .sort((left, right) => right.score - left.score || left.index - right.index)
    .slice(0, 3)
    .map(({ zh, en }) => ({ zh, en }));
}
