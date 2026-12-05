import type { ResearchLibraryDiscovery } from '../researchLibraryDiscoveryTypes';

const generic = new Set([
  'theorem',
  'lemma',
  'proof',
  'prove',
  'show',
  'have',
  'true',
  'false',
  'forall',
  'exists',
  'prop',
  'type',
  'by',
  'the',
  'for',
  'and',
  'with',
  'that',
  'this',
  'from',
  'using',
  'sorry',
  'mathbb',
  'operatorname',
  'in',
]);
export function libraryDiscoveryTerms(value: string): string[] {
  const terms = value.match(/[A-Za-z_][A-Za-z0-9_'.]*|[\p{Script=Han}]{2,}/gu) ?? [];
  const seen = new Set<string>();
  return terms
    .filter(
      term =>
        term.length > 1 &&
        term.length <= 60 &&
        !generic.has(term.toLocaleLowerCase()) &&
        !seen.has(term.toLocaleLowerCase()) &&
        Boolean(seen.add(term.toLocaleLowerCase())),
    )
    .slice(0, 10);
}
export function discoverySuggestedTerms(target: ResearchLibraryDiscovery): string[] {
  return libraryDiscoveryTerms([target.type, target.title, target.objective, ...target.premises].join(' '));
}
