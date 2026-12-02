import { leanLookupReference } from './leanSyntax';

const chinese = /\p{Script=Han}/u;
const words = new Intl.Segmenter('zh', { granularity: 'word' });
const filler = new Set([
  'a',
  'an',
  'the',
  'of',
  'to',
  'for',
  'with',
  'in',
  'on',
  'by',
  'and',
  'or',
  'is',
  'are',
  'its',
  'their',
  'find',
  'show',
  'prove',
  'how',
  'please',
  'does',
  'gives',
  'give',
  'theorem',
  'lemma',
  'identity',
  '的',
  '了',
  '请',
  '求',
  '怎样',
  '如何',
  '怎么',
  '定理',
  '恒等式',
]);

function normalize(value: string): string {
  return value
    .normalize('NFC')
    .replace(/([a-z\d])([A-Z])/gu, '$1 $2')
    .replace(/([A-Z]+)([A-Z][a-z])/gu, '$1 $2')
    .toLowerCase()
    .replace(/’/gu, "'")
    .replace(/\b([a-z]+)'s\b/gu, '$1')
    .replace(/帕[塞斯]瓦尔/gu, ' parseval ')
    .replace(/傅[里立]叶/gu, ' fourier ')
    .replace(/平方和/gu, ' square sum ')
    .replace(/平方|\b(?:squares?|squared)\b/gu, ' square ')
    .replace(/平均值|\b(?:mean|average)s?\b/gu, ' average ')
    .replace(/等于|\b(?:equals?|equalled)\b|=/gu, ' equal ')
    .replace(/系数|\bcoefficients?\b/gu, ' coeff ')
    .replace(/\bsums\b/gu, ' sum ')
    .replace(/\bfunctions?\b/gu, ' 函数 ');
}
const tokens = (value: string) => normalize(value).match(/[a-z0-9]+|\p{Script=Han}+/gu) ?? [];

/** Exact literal matching remains available for Lean names, notation and displayed scope conditions. */
export function frozenLibraryQuery(query: string) {
  const literalWords = query.trim().toLowerCase().split(/\s+/u).filter(Boolean);
  const naturalTerms = [
    ...new Set(
      tokens(query)
        .flatMap(token => (chinese.test(token) ? Array.from(words.segment(token), part => part.segment) : [token]))
        .filter(term => !filler.has(term)),
    ),
  ];
  const useNatural =
    naturalTerms.length <= 24 &&
    ((naturalTerms.length >= 2 && (chinese.test(query) || literalWords.length >= 2)) ||
      (naturalTerms.length === 1 && chinese.test(query) && !chinese.test(naturalTerms[0]!)));

  const reference = leanLookupReference(query);
  const identifier = reference?.name.toLowerCase();

  return (searchable: string, name: string, prepared?: () => FrozenLibrarySearchWords): number => {
    const qualified = name.toLowerCase(),
      shortName = qualified.split('.').at(-1);
    if (
      identifier === qualified ||
      (!reference?.rooted && identifier === shortName) ||
      (useNatural && naturalTerms.length === 1 && naturalTerms[0] === shortName)
    )
      return 3;
    const lower = searchable.toLowerCase();
    if (literalWords.every(term => lower.includes(term))) return 2;
    if (!useNatural) return 0;
    const { latin, han } = prepared?.() ?? frozenLibrarySearchWords(searchable);
    return naturalTerms.every(term => (chinese.test(term) ? han.some(part => part.includes(term)) : latin.has(term)))
      ? 1
      : 0;
  };
}

function frozenLibrarySearchWords(value: string) {
  const terms = [...new Set(tokens(value))];
  return { latin: new Set(terms.filter(term => !chinese.test(term))), han: terms.filter(term => chinese.test(term)) };
}
type FrozenLibrarySearchWords = ReturnType<typeof frozenLibrarySearchWords>;

const preparedEntries = new WeakMap<object, FrozenLibrarySearchWords>();

/** Generated text is immutable and reused by later directory and solver queries. */
export function matchFrozenLibraryEntry(
  match: ReturnType<typeof frozenLibraryQuery>,
  entry: { text: string },
  name: string,
) {
  return match(entry.text, name, () => {
    let prepared = preparedEntries.get(entry);
    if (!prepared) {
      prepared = frozenLibrarySearchWords(entry.text);
      preparedEntries.set(entry, prepared);
    }
    return prepared;
  });
}
