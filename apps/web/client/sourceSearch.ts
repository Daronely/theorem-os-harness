import type { SourceSelection } from './sourceText';

export type SourceMatch = SourceSelection & { line: number; column: number };
export type SourceReplacement = { from: number; to: number; text: string; count: number };
type ReplacementOptions = { caseSensitive?: boolean; selection?: SourceSelection; maxBytes?: number };

export type SourceSearchRuntime = {
  search_workbench_source(source: string, query: string, caseSensitive: boolean, maxMatches: number): Uint32Array;
  plan_workbench_source_replace(
    source: string,
    query: string,
    replacement: string,
    caseSensitive: boolean,
    start: number | undefined,
    end: number | undefined,
    maxBytes: number,
  ): SourceReplacement | 'too-large' | undefined;
};

let runtime: SourceSearchRuntime | undefined;

export function setSourceSearchRuntime(module: SourceSearchRuntime) {
  runtime = module;
}

export function findSourceMatches(source: string, query: string, caseSensitive = false, maxMatches = 1000) {
  const ranges = runtime?.search_workbench_source(source, query, caseSensitive, maxMatches);
  const matches: SourceMatch[] = [];
  if (!ranges) return { matches, truncated: false };
  for (let index = 1; index < ranges.length; index += 4) {
    matches.push({
      start: ranges[index]!,
      end: ranges[index + 1]!,
      line: ranges[index + 2]!,
      column: ranges[index + 3]!,
    });
  }
  return { matches, truncated: ranges[0] === 1 };
}

export function sourceReplaceEdit(
  source: string,
  query: string,
  replacement: string,
  options: ReplacementOptions = {},
) {
  return runtime?.plan_workbench_source_replace(
    source,
    query,
    replacement,
    options.caseSensitive ?? false,
    options.selection?.start,
    options.selection?.end,
    options.maxBytes ?? Infinity,
  );
}
