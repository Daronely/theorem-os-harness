import { describe, expect, it } from 'vitest';
import { leanLineTokens, leanTokens } from '../apps/web/client/sourceText';

describe('Lean reading tokens', () => {
  const text = (source: string) =>
    leanTokens(source).map(token => ({ text: source.slice(token.start, token.end), kind: token.kind }));

  it('keeps nested and unfinished comments intact instead of coloring their apparent code', () => {
    const nested = '/- theorem outer\n /- exact sorry -/\n trailing 42 -/';
    expect(text(`${nested}\n-- def x := sorry\ntheorem actual : True := by trivial`)).toEqual([
      { text: nested, kind: 'comment' },
      { text: '-- def x := sorry', kind: 'comment' },
      { text: 'theorem', kind: 'keyword' },
      { text: 'by', kind: 'keyword' },
      { text: 'trivial', kind: 'tactic' },
    ]);
    expect(text('/- open /- nested -/ theorem sorry')).toEqual([
      { text: '/- open /- nested -/ theorem sorry', kind: 'comment' },
    ]);
  });

  it('does not parse keywords inside escaped strings, characters, quoted names or identifiers', () => {
    const source =
      "def «theorem sorry» := \"exact \\\" sorry\"\ndef x' := 'α'\n-- retained comment\nfoo.sorry exact' sorry";
    expect(text(source)).toEqual([
      { text: 'def', kind: 'keyword' },
      { text: '"exact \\" sorry"', kind: 'string' },
      { text: 'def', kind: 'keyword' },
      { text: "'α'", kind: 'string' },
      { text: '-- retained comment', kind: 'comment' },
      { text: 'sorry', kind: 'placeholder' },
    ]);
  });

  it('recognizes ordinary proof syntax and keeps token ranges ordered and non-overlapping', () => {
    const source = "theorem α₂ (x' : Nat) : 42 = 0x2a := by\n  norm_num\nexample : True := by admit";
    const tokens = leanTokens(source);
    expect(tokens.map(token => source.slice(token.start, token.end))).toEqual([
      'theorem',
      '42',
      '0x2a',
      'by',
      'norm_num',
      'example',
      'by',
      'admit',
    ]);
    for (const [index, token] of tokens.entries()) {
      expect(token.start).toBeGreaterThanOrEqual(index ? tokens[index - 1]!.end : 0);
      expect(token.end).toBeGreaterThan(token.start);
      expect(token.end).toBeLessThanOrEqual(source.length);
    }
  });

  it('bounds token output for large inputs and still handles unclosed strings as inert text', () => {
    const tokens = leanTokens('theorem '.repeat(9000));
    expect(tokens.length).toBeLessThanOrEqual(8000);
    expect(text('"theorem <img src=x> sorry')).toEqual([{ text: '"theorem <img src=x> sorry', kind: 'string' }]);
    expect(leanTokens('')).toEqual([]);
  });
});

describe('Lean lines for numbered code', () => {
  const lines = (source: string) =>
    leanLineTokens(source).map(line => ({
      line: source.slice(line.start, line.end),
      tokens: line.tokens.map(token => `${token.kind}:${source.slice(token.start, token.end)}`),
    }));

  it('numbers blank lines but not the empty end after the final line break', () => {
    expect(lines('namespace A\n\ntheorem t : True := by trivial\n')).toEqual([
      { line: 'namespace A', tokens: ['keyword:namespace'] },
      { line: '', tokens: [] },
      { line: 'theorem t : True := by trivial', tokens: ['keyword:theorem', 'keyword:by', 'tactic:trivial'] },
    ]);
    expect(lines('')).toEqual([{ line: '', tokens: [] }]);
    expect(lines('\n')).toEqual([{ line: '', tokens: [] }]);
    expect(lines('a\n\n')).toEqual([
      { line: 'a', tokens: [] },
      { line: '', tokens: [] },
    ]);
  });

  it('cuts a block comment at its line breaks so each line keeps its own colour', () => {
    expect(lines('/- one\ntwo -/ exact sorry')).toEqual([
      { line: '/- one', tokens: ['comment:/- one'] },
      { line: 'two -/ exact sorry', tokens: ['comment:two -/', 'tactic:exact', 'placeholder:sorry'] },
    ]);
  });

  it('covers the source without overlap, so the lines joined again are the text', () => {
    const source = 'theorem α₂ : 1 = 1 := by\n  /- a\n\n b -/ rfl\n-- note';
    const result = leanLineTokens(source);
    expect(result.map(line => source.slice(line.start, line.end)).join('\n')).toBe(source);
    for (const line of result)
      for (const [index, token] of line.tokens.entries()) {
        expect(token.start).toBeGreaterThanOrEqual(index ? line.tokens[index - 1]!.end : line.start);
        expect(token.end).toBeLessThanOrEqual(line.end);
      }
  });
});
