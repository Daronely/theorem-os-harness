import { leanTokens, type LeanToken } from './sourceText';

/**
 * Pure helpers for the explanation page: highlighted Lean lines, explanation estimates and source-preserving prose.
 * Nothing here touches the DOM, so model text can only ever reach the page as text nodes.
 */
export type LeanSegment = { text: string; kind?: LeanToken['kind'] };

/** One entry per line of the proof file (line 1 first), each split at the highlighting tokens that cross it. */
export function leanLines(source: string): LeanSegment[][] {
  const text = source.replaceAll('\r\n', '\n'),
    lines: LeanSegment[][] = [[]];
  const push = (from: number, to: number, kind?: LeanToken['kind']) => {
    let start = from;
    while (start < to) {
      const newline = text.indexOf('\n', start),
        end = newline < 0 || newline >= to ? to : newline;
      if (end > start)
        lines.at(-1)!.push(kind ? { text: text.slice(start, end), kind } : { text: text.slice(start, end) });
      if (end < to) lines.push([]);
      start = end + 1;
    }
  };
  let offset = 0;
  for (const token of leanTokens(text)) {
    push(offset, token.start);
    push(token.start, token.end, token.kind);
    offset = token.end;
  }
  push(offset, text.length);
  // A final newline ends the last line rather than starting an empty one.
  if (lines.length > 1 && !lines.at(-1)!.length && text.endsWith('\n')) lines.pop();
  return lines;
}

/** Time and tokens scaled linearly by declarations from one measured run, capped by the limits. */
export function explanationEstimate(
  declarations: number,
  reference: { declarations: number; seconds: number; tokens: number },
  limits: { maxRunSeconds: number; maxTotalTokens: number },
) {
  const scale = Math.max(1, declarations) / Math.max(1, reference.declarations);
  return {
    seconds: Math.min(limits.maxRunSeconds || Infinity, Math.round(reference.seconds * scale)),
    tokens: Math.min(limits.maxTotalTokens || Infinity, Math.round(reference.tokens * scale)),
  };
}
/** Prose split at code, bold, delimited mathematics and unambiguous mathematical expressions in older records. */
export type ProseSegment = { kind: 'text' | 'code' | 'strong' | 'math' | 'display'; text: string };
type TextRange = { start: number; end: number };
type ProseEnvironment = { end: number; text: string; complete: boolean; supported: boolean };
export type ProseRun = { segments: ProseSegment[]; link?: number; marked?: true };
export type RichProseRuntime = {
  rich_prose_segments(text: string): string;
  rich_prose_linked(text: string, links: string, marks: string): string;
  rich_prose_environment(text: string, start: number): string;
};

let proseRuntime: RichProseRuntime | undefined;
export function setRichProseRuntime(module: RichProseRuntime) {
  proseRuntime = module;
}

export function proseSegments(text: string): ProseSegment[] {
  if (proseRuntime) return JSON.parse(proseRuntime.rich_prose_segments(text)) as ProseSegment[];
  // If the browser module cannot load, the source remains readable.
  return text ? [{ kind: 'text', text }] : [];
}

export function proseMathEnvironment(text: string, start = 0): ProseEnvironment | undefined {
  if (!proseRuntime) return;
  return (JSON.parse(proseRuntime.rich_prose_environment(text, start)) as ProseEnvironment | null) ?? undefined;
}

export function linkedProse(text: string, links: readonly TextRange[], marks: readonly TextRange[] = []): ProseRun[] {
  if (proseRuntime)
    return JSON.parse(proseRuntime.rich_prose_linked(text, JSON.stringify(links), JSON.stringify(marks))) as ProseRun[];
  return text ? [{ segments: proseSegments(text) }] : [];
}

export type QuotePiece = { start: number; end: number; quote: number; quotes: number[]; wider: number[][] };
type Quote = { start: number; end: number; placed: boolean; hidden?: boolean };
export type FormalizationQuoteRuntime = {
  covers_all(whole: string, quote: string): boolean;
  whole_quotes(whole: string, quotes: string): Uint32Array;
  quote_pieces(text: string, quotes: string): string;
  quote_range(text: string, start: number, end: number): Uint32Array;
};
let quoteRuntime: FormalizationQuoteRuntime;
export function setFormalizationQuoteRuntime(module: FormalizationQuoteRuntime) {
  quoteRuntime = module;
}

export function coversAll(whole: string, quote: string): boolean {
  return quoteRuntime.covers_all(whole, quote);
}

export function wholeQuotes(whole: string, quotes: readonly (string | null)[]): Set<number> {
  return new Set(quoteRuntime.whole_quotes(whole, JSON.stringify(quotes)));
}

export function quoteRange(text: string, start: number, end: number) {
  const range = quoteRuntime.quote_range(text, start, end);
  return range.length ? { start: range[0]!, end: range[1]! } : undefined;
}

export function quotePieces(text: string, quotes: readonly (Quote | null)[]): QuotePiece[] {
  return JSON.parse(quoteRuntime.quote_pieces(text, JSON.stringify(quotes))) as QuotePiece[];
}
