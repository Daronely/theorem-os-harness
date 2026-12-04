import data from './mathlibTheoremAliasData.json';
type Declaration = Readonly<{ name: string; module: string }>;
type Entry = {
  names: readonly string[];
  declarations: readonly Declaration[];
  /** A description must contain at least one phrase from each group. */
  chineseDescription?: readonly (readonly string[])[];
};

// Common mathematical names can differ completely from the Lean identifiers. These
// aliases only nominate declarations. Retrieval still resolves them in the pinned corpus.
const entries: readonly Entry[] = data;

function normalizeName(text: string): string {
  return text
    .normalize('NFKD')
    .toLowerCase()
    .replace(/\p{M}|['’]/gu, '')
    .replace(/[^\p{L}\p{N}]+/gu, ' ')
    .trim()
    .replace(/ (?:theorem|principle|lemma)$/u, '')
    .replace(/(?<=\p{Script=Han}) (?=\p{Script=Han})/gu, '');
}

const indexedNames = new Map(entries.flatMap(entry => entry.names.map(name => [normalizeName(name), entry] as const)));

export function mathlibTheoremAliases(query: string): readonly Declaration[] {
  const normalized = normalizeName(query);
  const exact = indexedNames.get(normalized);
  if (exact) return exact.declarations;
  if (!/\p{Script=Han}/u.test(normalized)) return [];
  return entries
    .filter(entry => entry.chineseDescription?.every(group => group.some(phrase => normalized.includes(phrase))))
    .flatMap(entry => entry.declarations);
}
