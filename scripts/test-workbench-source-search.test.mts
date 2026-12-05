import { describe, expect, it } from 'bun:test';
import {
  findSourceMatches,
  setSourceSearchRuntime,
  sourceReplaceEdit,
  type SourceSearchRuntime,
} from '../apps/web/client/sourceSearch';

const moduleUrl = new URL('../out/web/browser/workbench.js', import.meta.url);
const runtime: SourceSearchRuntime & { initSync(options: { module: Uint8Array }): unknown } = await import(
  moduleUrl.href
);
runtime.initSync({ module: await Bun.file(new URL('workbench_bg.wasm', moduleUrl)).bytes() });
setSourceSearchRuntime(runtime);

describe('literal source search', () => {
  it('treats regular expression punctuation, markup and spaces as literal text', () => {
    const query = '<tag> a+b[0].*? \\x';
    const source = `prefix\n${query}\nnot a wildcard\n${query}`;
    const result = findSourceMatches(source, query);
    expect(result.matches.map(match => source.slice(match.start, match.end))).toEqual([query, query]);
    expect(result.matches.map(({ line, column }) => ({ line, column }))).toEqual([
      { line: 2, column: 1 },
      { line: 4, column: 1 },
    ]);
    expect(result.truncated).toBe(false);
  });

  it('keeps Unicode offsets valid while reporting readable line and column positions', () => {
    const source = '😀α Needle\nβ needle';
    expect(findSourceMatches(source, 'NEEDLE').matches).toEqual([
      { start: 4, end: 10, line: 1, column: 4 },
      { start: 13, end: 19, line: 2, column: 3 },
    ]);
    expect(findSourceMatches(source, 'Needle', true).matches).toHaveLength(1);
    expect(findSourceMatches(source, 'NEEDLE', true).matches).toHaveLength(0);
  });

  it('preserves UTF-16 offsets and original text for supplementary characters and lone surrogates', () => {
    const source = '𐐀 �\ud800\n𐐨';
    expect(findSourceMatches(source, '𐐨').matches).toEqual([
      { start: 0, end: 2, line: 1, column: 1 },
      { start: 6, end: 8, line: 2, column: 1 },
    ]);
    expect(findSourceMatches(source, '\ud800').matches).toEqual([{ start: 4, end: 5, line: 1, column: 4 }]);
    expect(replace(source, '𐐨', 'β\ud801')).toEqual({ source: 'β\ud801 �\ud800\nβ\ud801', count: 2 });
  });

  it('supports matches across lexical boundaries and line breaks without changing the source', () => {
    const source = 'theorem α : True := by\n  exact True.intro';
    const query = 'True := by\n  exact';
    const result = findSourceMatches(source, query);
    expect(result.matches).toEqual([{ start: 12, end: 30, line: 1, column: 13 }]);
    expect(source.slice(result.matches[0]!.start, result.matches[0]!.end)).toBe(query);
    expect(findSourceMatches('aaaa', 'aa').matches.map(match => [match.start, match.end])).toEqual([
      [0, 2],
      [2, 4],
    ]);
  });

  it('distinguishes an exact result limit from omitted matches', () => {
    expect(findSourceMatches('x x', 'x', false, 2)).toMatchObject({
      matches: [{ start: 0 }, { start: 2 }],
      truncated: false,
    });
    expect(findSourceMatches('x x x', 'x', false, 2)).toMatchObject({
      matches: [{ start: 0 }, { start: 2 }],
      truncated: true,
    });
    expect(findSourceMatches('x '.repeat(1001), 'x')).toMatchObject({ truncated: true });
    expect(findSourceMatches('x '.repeat(1001), 'x').matches).toHaveLength(1000);
  });

  it('rejects empty or overlong queries without producing empty ranges', () => {
    for (const query of ['', 'a'.repeat(257)])
      expect(findSourceMatches('a'.repeat(300), query)).toEqual({ matches: [], truncated: false });
    expect(findSourceMatches('a'.repeat(256), 'a'.repeat(256)).matches).toHaveLength(1);
    expect(findSourceMatches('', 'a')).toEqual({ matches: [], truncated: false });
  });
});

function replace(
  source: string,
  query: string,
  replacement: string,
  options?: Parameters<typeof sourceReplaceEdit>[3],
) {
  const edit = sourceReplaceEdit(source, query, replacement, options);
  expect(edit).toBeTruthy();
  expect(edit).not.toBe('too-large');
  if (!edit || edit === 'too-large') throw new Error('Expected an editable replacement');
  return { source: source.slice(0, edit.from) + edit.text + source.slice(edit.to), count: edit.count };
}

describe('literal source replacement', () => {
  it('keeps regex punctuation, replacement tokens, backslashes and markup literal', () => {
    const query = '[a+b].*? \\x',
      replacement = "$& $1 $$ $` $' \\n <img src=x>";
    const source = `-- before ${query}\n-- ${query} after`;
    expect(replace(source, query, replacement)).toEqual({
      source: `-- before ${replacement}\n-- ${replacement} after`,
      count: 2,
    });
  });

  it('replaces only the exact selected occurrence and preserves neighboring text and Unicode', () => {
    const source = '🙂 needle\nα needle\nneedle',
      start = source.indexOf('needle', 4);
    expect(replace(source, 'needle', 'β🙂', { selection: { start, end: start + 6 } })).toEqual({
      source: '🙂 needle\nα β🙂\nneedle',
      count: 1,
    });
  });

  it('does not accept a substring or overlap that is not an actual search match', () => {
    expect(sourceReplaceEdit('aaaa', 'aa', 'b', { selection: { start: 1, end: 3 } })).toBeUndefined();
    expect(sourceReplaceEdit('needle', 'needle', 'x', { selection: { start: 0, end: 3 } })).toBeUndefined();
    expect(sourceReplaceEdit('x needle', 'needle', 'x', { selection: { start: 0, end: 6 } })).toBeUndefined();
  });

  it('uses non-overlapping matches from the original source and never recursively replaces inserted text', () => {
    expect(replace('aaaaa', 'aa', 'aaa')).toEqual({ source: 'aaaaaaa', count: 2 });
    expect(replace('x x', 'x', 'xx')).toEqual({ source: 'xx xx', count: 2 });
  });

  it('replaces the full file beyond the displayed 1000 matches', () => {
    const source = `prefix\n${'needle '.repeat(1203)}\nlast needle`;
    const result = replace(source, 'needle', 'α');
    expect(result).toEqual({ source: `prefix\n${'α '.repeat(1203)}\nlast α`, count: 1204 });
    expect(result.source.includes('needle')).toBe(false);
  });

  it('deletes matches with an empty replacement, including a source consisting entirely of matches', () => {
    expect(replace('-- a\n-- a\n', 'a', '')).toEqual({ source: '-- \n-- \n', count: 2 });
    expect(replace('aaaa', 'aa', '')).toEqual({ source: '', count: 2 });
    expect(replace('x\nx\n', 'x\n', '')).toEqual({ source: '', count: 2 });
  });

  it('shares Unicode case folding with literal search and counts only text that changes', () => {
    expect(replace('k K K', 'k', 'K')).toEqual({ source: 'K K K', count: 2 });
    expect(replace('k K K', 'k', 'K', { caseSensitive: true })).toEqual({ source: 'K K K', count: 1 });
    expect(replace('β Β β', 'β', 'β')).toEqual({ source: 'β β β', count: 1 });
  });

  it('does not plan edits for unchanged text, absent matches, or invalid queries', () => {
    expect(sourceReplaceEdit('same same', 'same', 'same')).toBeUndefined();
    expect(sourceReplaceEdit('same', 'absent', 'x')).toBeUndefined();
    for (const query of ['', 'a'.repeat(257)]) expect(sourceReplaceEdit('a'.repeat(300), query, 'x')).toBeUndefined();
  });

  it('measures the entire resulting source in UTF-8 before building a large replacement', () => {
    const source = '-- α α';
    expect(sourceReplaceEdit(source, 'α', '🙂', { maxBytes: 10 })).toBe('too-large');
    expect(replace(source, 'α', '🙂', { maxBytes: 12 })).toEqual({ source: '-- 🙂 🙂', count: 2 });
    expect(sourceReplaceEdit('x'.repeat(5000), 'x', 'long'.repeat(5000), { maxBytes: 32768 })).toBe('too-large');
  });

  it('allows shrinking an oversized draft but blocks further growth', () => {
    const source = 'prefix α α';
    expect(replace(source, 'α', 'a', { maxBytes: 4 })).toEqual({ source: 'prefix a a', count: 2 });
    expect(sourceReplaceEdit(source, 'α', '🙂', { maxBytes: 4 })).toBe('too-large');
    expect(replace(source, 'α', 'β', { maxBytes: 4 })).toEqual({ source: 'prefix β β', count: 2 });
  });

  it.each([
    [-1, 2],
    [0, 0],
    [2, 1],
    [0, 4],
    [0.5, 2],
    [0, 1.5],
    [NaN, 1],
    [0, Infinity],
  ])('rejects invalid selection offsets %s..%s', (start, end) => {
    expect(sourceReplaceEdit('aaa', 'a', 'b', { selection: { start, end } })).toBeUndefined();
  });
});
